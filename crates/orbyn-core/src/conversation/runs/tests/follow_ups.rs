//! Scheduled and follow-up tasks firing into real threads with a scripted engine.

use super::*;

fn task(project: &str, schedule: orbyn_contracts::TaskSchedule) -> orbyn_contracts::UpsertTask {
    orbyn_contracts::UpsertTask {
        id: None,
        project_id: project.to_owned(),
        thread_id: None,
        name: "After".into(),
        prompt: "next step".into(),
        engine: "script".into(),
        model: None,
        permission_mode: None,
        schedule,
        prerequisite: None,
        crew_workflow: None,
        signature: None,
        secret: None,
        filters: Vec::new(),
        dedupe: None,
        max_age_seconds: None,
        timestamp_path: None,
    }
}

fn follow_up(project: &str, target: &str, on_success: bool) -> orbyn_contracts::UpsertTask {
    task(
        project,
        orbyn_contracts::TaskSchedule {
            kind: "after_thread".into(),
            every_minutes: None,
            time: None,
            weekdays: Vec::new(),
            utc_offset_minutes: 0,
            after_thread: Some(target.to_owned()),
            only_on_success: on_success,
        },
    )
}

fn finishing() -> Script {
    Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    })
}

#[tokio::test]
async fn a_follow_up_fires_once_for_each_run_that_ends_and_not_for_old_ones() {
    let f = fixture(finishing()).await;
    let project = f.core.store.thread(&f.thread).unwrap().project_id;
    let first = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &first.id).await;

    let task = f
        .core
        .save_task(follow_up(&project, &f.thread, true), "t")
        .unwrap();
    assert!(task.next_run_at.is_none());
    f.core.run_due_tasks().await;
    let threads = |core: &Core| {
        core.store
            .list_threads(Some(&project), false)
            .unwrap()
            .len()
    };
    assert_eq!(
        threads(&f.core),
        1,
        "a run from before the task does not count"
    );

    let second = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &second.id).await;
    f.core.run_due_tasks().await;
    f.core.run_due_tasks().await;
    assert_eq!(threads(&f.core), 2, "once, however often the clock ticks");
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn a_follow_up_cannot_claim_a_run_after_its_source_moves_to_another_project() {
    let f = fixture(finishing()).await;
    let original = f.core.store.thread(&f.thread).unwrap().project_id;
    let old = f
        .core
        .save_task(follow_up(&original, &f.thread, true), "t")
        .unwrap();
    let other = f.core.new_project("other", false, None).await.unwrap();
    f.core.store.trust_project(&other.id, "t").unwrap();
    let moved = f.core.move_thread(&f.thread, Some(&other.id)).unwrap();
    assert_eq!(moved.project_id, other.id);

    // The same source is still a valid trigger for its new project.
    let local = f
        .core
        .save_task(follow_up(&other.id, &f.thread, true), "t")
        .unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    f.core.run_due_tasks().await;
    f.core.run_due_tasks().await;

    let history = f.core.task_runs(&local.id).unwrap();
    assert_eq!(history.len(), 1);
    let target = history[0].thread_id.as_deref().unwrap();
    assert_ne!(target, f.thread.as_str());
    assert_eq!(f.core.store.thread(target).unwrap().project_id, other.id);
    let follow = f.core.store.latest_run(target).unwrap().unwrap();
    assert_eq!(
        until_terminal(&f.core, &follow.id).await,
        RunState::Completed
    );
    f.core.runs.shutdown().await;

    assert!(f.core.store.task(&old.id).unwrap().after_run.is_none());
    assert!(f.core.task_runs(&old.id).unwrap().is_empty());
    assert!(f.core.store.list_queue(&f.thread).unwrap().is_empty());
    let threads = f.core.store.list_threads(Some(&original), false).unwrap();
    assert!(threads.is_empty(), "unexpected old-project thread");
}

#[tokio::test]
async fn a_follow_up_can_ask_for_success_and_cannot_follow_itself() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let outcome = EngineOutcome::Failed("no".into());
            let _ = events.send(EngineEvent::Finished(outcome)).await;
        })
    });
    let f = fixture(script).await;
    let project = f.core.store.thread(&f.thread).unwrap().project_id;
    let task = f
        .core
        .save_task(follow_up(&project, &f.thread, true), "t")
        .unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
    f.core.run_due_tasks().await;
    let threads = f.core.store.list_threads(Some(&project), false).unwrap();
    assert_eq!(threads.len(), 1, "a failed run sets off nothing here");
    let kept = f.core.store.task(&task.id).unwrap();
    assert_eq!(kept.after_run.as_deref(), Some(run.id.as_str()));

    let mut itself = follow_up(&project, &f.thread, false);
    itself.thread_id = Some(f.thread.clone());
    assert!(f.core.save_task(itself, "t").is_err());
    let mut unnamed = follow_up(&project, &f.thread, false);
    unnamed.schedule.after_thread = None;
    assert!(f.core.save_task(unnamed, "t").is_err());
    let mut elsewhere = follow_up(&project, "nothing", false);
    elsewhere.name = "x".into();
    assert!(f.core.save_task(elsewhere, "t").is_err());
}

#[tokio::test]
async fn an_overdue_interval_fires_once_across_restarts_with_its_saved_targets() {
    use orbyn_contracts::PermissionMode::AutoEdits;

    let finish = finishing();
    let f = fixture(Arc::new(move |spec, events, cancel| {
        assert_eq!(spec.model.as_deref(), Some("saved-model"));
        assert_eq!(spec.mode, AutoEdits);
        finish(spec, events, cancel)
    }))
    .await;
    let project = f.core.store.thread(&f.thread).unwrap().project_id;
    let mut request = task(
        &project,
        orbyn_contracts::TaskSchedule {
            kind: "interval".into(),
            every_minutes: Some(60),
            time: None,
            weekdays: Vec::new(),
            utc_offset_minutes: 0,
            after_thread: None,
            only_on_success: false,
        },
    );
    request.model = Some("saved-model".into());
    request.permission_mode = Some(AutoEdits);
    let mut saved = f.core.save_task(request, "t").unwrap();
    assert!(saved.enabled);
    // Three missed slots. Leave a half-hour margin and distinguish the grid from now + 1h.
    let anchor = crate::util::unix_now() - 9_000;
    saved.next_run_at = Some(crate::util::format_unix(anchor));
    f.core.store.save_task(&saved, Some(anchor), None).unwrap();
    let driver = f.core.engines.driver("script").unwrap();
    drop(f.core);

    let reopen = || {
        let mut config = CoreConfig::new(f._dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        core.engines.register(driver.clone());
        core
    };
    let core = reopen();
    core.run_due_tasks().await;
    let history = core.task_runs(&saved.id).unwrap();
    assert_eq!(history.len(), 1);
    let firing = &history[0];
    assert_eq!(firing.source, "schedule");
    let thread = core
        .store
        .thread(firing.thread_id.as_ref().unwrap())
        .unwrap();
    assert_eq!(thread.engine, "script");
    let run = core.store.latest_run(&thread.id).unwrap().unwrap();
    core.run_due_tasks().await;
    assert_eq!(until_terminal(&core, &run.id).await, RunState::Completed);
    assert_eq!(core.task_runs(&saved.id).unwrap().len(), 1);
    core.runs.shutdown().await;
    drop(core);

    let restarted = reopen();
    restarted.run_due_tasks().await;
    let history = restarted.task_runs(&saved.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, firing.id);
    assert_eq!(history[0].outcome, "completed");
    let next = restarted.store.task(&saved.id).unwrap().next_run_at;
    assert_eq!(next, Some(crate::util::format_unix(anchor + 3 * 3600)));
}
