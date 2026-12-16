use super::*;

#[tokio::test]
async fn the_clock_fires_due_tasks_and_a_refusal_is_recorded_and_rescheduled() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core
        .save_task(
            orbyn_contracts::UpsertTask {
                id: None,
                project_id: project.id,
                thread_id: None,
                name: "Tick".into(),
                prompt: "hi".into(),
                engine: "claude".into(),
                schedule: orbyn_contracts::TaskSchedule {
                    kind: "interval".into(),
                    every_minutes: Some(5),
                    time: None,
                    weekdays: Vec::new(),
                    utc_offset_minutes: 0,
                    after_thread: None,
                    only_on_success: false,
                },
                signature: None,
                secret: None,
                filters: Vec::new(),
                dedupe: None,
                max_age_seconds: None,
                timestamp_path: None,
            },
            "user",
        )
        .unwrap();
    let start = crate::util::unix_now();
    assert!(core.store.due_tasks(start).unwrap().is_empty());
    // An hour asleep misses twelve intervals. Catch up once, then schedule from now.
    core.store
        .save_task(&task, Some(start - 3600), None)
        .unwrap();
    core.run_due_tasks().await;
    let after = core.store.task(&task.id).unwrap();
    assert!(after.last_status.contains("rust"), "{}", after.last_status);
    assert!(
        core.store.due_tasks(start).unwrap().is_empty(),
        "it moved on"
    );
    core.run_due_tasks().await;
    assert_eq!(core.task_runs(&task.id).unwrap().len(), 1);
    let paused = core.set_task_enabled(&task.id, false).unwrap();
    assert!(paused.next_run_at.is_none());
    assert!(core.store.due_tasks(start + 3600).unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_firing_is_in_the_history_with_its_reason() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();

    assert!(matches!(
        core.run_task(&task.id).await,
        Err(CoreError::FolderUntrusted)
    ));

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].outcome, "refused");
    assert_eq!(history[0].source, "manual");
    assert!(history[0].error.is_some() && history[0].thread_id.is_none());
}

#[tokio::test]
async fn the_history_keeps_the_last_fifty_firings_newest_first() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    for n in 0..55 {
        core.store
            .record_task_run(&task.id, "schedule", None, "refused", Some(&n.to_string()))
            .unwrap();
    }

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 50);
    assert_eq!(history[0].error.as_deref(), Some("54"));
    assert_eq!(history[49].error.as_deref(), Some("5"));
}

/// A firing as production makes it: noted, queued, then linked to its message.
fn fire_into(core: &Core, task: &str, thread: &str) -> String {
    let began = core.store.begin_task_run(task, "manual").unwrap();
    let message = core
        .store
        .enqueue(
            thread,
            "go",
            &[],
            &orbyn_contracts::ModelSelection::default(),
        )
        .unwrap();
    core.store
        .finish_task_run(&began, Some(thread), Some(&message.id), "started", None)
        .unwrap();
    message.id
}

#[tokio::test]
async fn a_started_firing_reports_how_its_threads_run_ended() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    let thread = thread_in(&core, &project).await;
    fire_into(&core, &task.id, &thread.id);
    assert_eq!(core.task_runs(&task.id).unwrap()[0].outcome, "queued");

    let (run, _) = core.store.admit_next(&thread.id, "t").unwrap().unwrap();
    assert_eq!(core.task_runs(&task.id).unwrap()[0].outcome, "running");
    core.store
        .finish_run(&run.id, orbyn_contracts::RunState::Completed, None)
        .unwrap();

    let ended = &core.task_runs(&task.id).unwrap()[0];
    assert_eq!(ended.outcome, "completed");
    assert!(ended.ended_at.is_some());
}

#[tokio::test]
async fn firings_into_one_fixed_thread_each_show_their_own_run() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    let thread = thread_in(&core, &project).await;
    // A person's own message was already waiting in the thread.
    core.store
        .enqueue(
            &thread.id,
            "mine",
            &[],
            &orbyn_contracts::ModelSelection::default(),
        )
        .unwrap();
    fire_into(&core, &task.id, &thread.id);
    fire_into(&core, &task.id, &thread.id);

    let (mine, _) = core.store.admit_next(&thread.id, "t").unwrap().unwrap();
    core.store
        .finish_run(&mine.id, orbyn_contracts::RunState::Completed, None)
        .unwrap();
    assert_eq!(core.task_runs(&task.id).unwrap()[0].outcome, "queued");
    let (first, _) = core.store.admit_next(&thread.id, "t").unwrap().unwrap();
    core.store
        .finish_run(&first.id, orbyn_contracts::RunState::Completed, None)
        .unwrap();
    let (_second, _) = core.store.admit_next(&thread.id, "t").unwrap().unwrap();

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(
        history[0].outcome, "running",
        "the newer firing has the second run"
    );
    assert_eq!(
        history[1].outcome, "completed",
        "the older one has the first"
    );
}

#[tokio::test]
async fn a_firing_taken_out_of_the_queue_by_hand_is_cancelled() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    let thread = thread_in(&core, &project).await;
    let message = fire_into(&core, &task.id, &thread.id);
    core.store.remove_queued(&message).unwrap();
    assert_eq!(core.task_runs(&task.id).unwrap()[0].outcome, "cancelled");
}

#[tokio::test]
async fn a_firing_still_starting_is_settled_as_interrupted_when_the_service_restarts() {
    let dir = TempDir::new();
    let path = dir.path().join("db.sqlite");
    let store = crate::store::Store::open(&path, "a").unwrap();
    let project = store
        .add_project(crate::store::NewProject {
            path: "/p",
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let task = interval_task(&project.id);
    let scheduled = orbyn_contracts::ScheduledTask {
        id: "t1".into(),
        project_id: project.id,
        thread_id: None,
        name: task.name,
        prompt: task.prompt,
        engine: task.engine,
        schedule: task.schedule,
        enabled: true,
        signature: None,
        has_secret: false,
        filters: Vec::new(),
        dedupe: None,
        max_age_seconds: None,
        timestamp_path: None,
        next_run_at: None,
        last_run_at: None,
        last_status: "never".into(),
        created_at: crate::util::now(),
        after_run: None,
    };
    store.save_task(&scheduled, None, None).unwrap();
    store.begin_task_run("t1", "manual").unwrap();
    assert_eq!(store.task_runs("t1").unwrap()[0].outcome, "starting");
    drop(store);

    let reopened = crate::store::Store::open(&path, "b").unwrap();
    assert_eq!(reopened.task_runs("t1").unwrap()[0].outcome, "interrupted");
}

async fn due(core: &Core, task: &orbyn_contracts::ScheduledTask) {
    core.store
        .save_task(task, Some(crate::util::unix_now() - 1), None)
        .unwrap();
    core.run_due_tasks().await;
}

#[tokio::test]
async fn a_due_task_waits_when_its_engine_is_near_a_limit_and_the_preference_is_on() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    crate::agents::usage::limits_tests::register_report(
        &core,
        "limit-fixture",
        serde_json::json!({
            "rateLimits": {"primary": {"usedPercent": 95.0, "windowDurationMins": 300}}
        }),
    );
    let mut input = interval_task(&project.id);
    input.engine = "limit-fixture".into();
    let task = core.save_task(input, "user").unwrap();
    core.set_preferences(
        None,
        &BTreeMap::from([("task_skip_near_limit".into(), true.into())]),
    )
    .unwrap();

    due(&core, &task).await;

    let after = core.store.task(&task.id).unwrap();
    assert!(
        after.last_status.starts_with("skipped"),
        "{}",
        after.last_status
    );
    assert!(after.last_run_at.is_none());
    assert_eq!(core.task_runs(&task.id).unwrap()[0].outcome, "skipped");
}

#[tokio::test]
async fn a_due_task_fires_near_a_limit_when_the_preference_is_off() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    crate::agents::usage::limits_tests::register_report(
        &core,
        "limit-fixture",
        serde_json::json!({
            "rateLimits": {"primary": {"usedPercent": 95.0, "windowDurationMins": 300}}
        }),
    );
    let mut input = interval_task(&project.id);
    input.engine = "limit-fixture".into();
    let task = core.save_task(input, "user").unwrap();

    due(&core, &task).await;

    assert_eq!(core.task_runs(&task.id).unwrap()[0].outcome, "refused");
}
