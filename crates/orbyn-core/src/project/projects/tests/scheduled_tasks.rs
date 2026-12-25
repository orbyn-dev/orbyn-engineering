use super::*;
use crate::app::CoreConfig;
use crate::conversation::automations::next_after_fire;

#[tokio::test]
async fn a_task_keeps_its_saved_model_and_permission_mode() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let mut request = interval_task(&project.id);
    request.model = Some("opus".into());
    request.permission_mode = Some(orbyn_contracts::PermissionMode::AutoEdits);
    let saved = core.save_task(request, "user").unwrap();
    assert_eq!(saved.model.as_deref(), Some("opus"));
    assert_eq!(
        saved.permission_mode,
        Some(orbyn_contracts::PermissionMode::AutoEdits)
    );
    let stored = core.store.task(&saved.id).unwrap();
    assert_eq!(stored.model.as_deref(), Some("opus"));
    assert_eq!(
        stored.permission_mode,
        Some(orbyn_contracts::PermissionMode::AutoEdits)
    );
}

#[tokio::test]
async fn a_fired_task_creates_its_new_thread_with_the_saved_targets() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let mut request = interval_task(&project.id);
    request.model = Some("opus".into());
    request.permission_mode = Some(orbyn_contracts::PermissionMode::AutoEdits);
    let task = core.save_task(request, "user").unwrap();
    let thread = core
        .store
        .thread(&core.run_task(&task.id).await.unwrap())
        .unwrap();
    assert_eq!(thread.engine, "claude");
    assert_eq!(thread.model.as_deref(), Some("opus"));
    assert_eq!(
        thread.lifecycle.as_ref().unwrap().permission_mode,
        orbyn_contracts::PermissionMode::AutoEdits
    );

    let mut cleared = interval_task(&project.id);
    cleared.id = Some(task.id.clone());
    let cleared = core.save_task(cleared, "user").unwrap();
    assert!(cleared.model.is_none());
    assert!(cleared.permission_mode.is_none());
    // The first firing remembered opus as the engine's last selection; clearing the task
    // falls back to the engine default instead of carrying the task's old target.
    core.store
        .remember_selection("claude", &orbyn_contracts::ModelSelection::default())
        .unwrap();
    let default_thread = core
        .store
        .thread(&core.run_task(&cleared.id).await.unwrap())
        .unwrap();
    assert_eq!(default_thread.model, None);
    assert_eq!(
        default_thread.lifecycle.unwrap().permission_mode,
        orbyn_contracts::PermissionMode::FullAccess
    );
}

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
                model: None,
                permission_mode: None,
                schedule: orbyn_contracts::TaskSchedule {
                    kind: "interval".into(),
                    every_minutes: Some(5),
                    time: None,
                    weekdays: Vec::new(),
                    utc_offset_minutes: 0,
                    after_thread: None,
                    only_on_success: false,
                },
                prerequisite: None,
                crew_workflow: None,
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
    // An hour asleep misses twelve five-minute intervals. Catch up once, then land on the next
    // slot of the original grid (not now + five minutes, which would walk the schedule later).
    let anchor = start - 3600;
    core.store.save_task(&task, Some(anchor), None).unwrap();
    core.run_due_tasks().await;
    let after = core.store.task(&task.id).unwrap();
    assert!(after.last_status.contains("rust"), "{}", after.last_status);
    let next = after
        .next_run_at
        .as_deref()
        .and_then(crate::util::parse_time)
        .expect("a next slot");
    assert_eq!(
        (next - anchor) % 300,
        0,
        "next keeps the original 5-minute anchor"
    );
    assert!(
        next > crate::util::unix_now(),
        "the next slot is still ahead"
    );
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
async fn an_interval_keeps_its_anchor_across_missed_ticks_and_a_restart_does_not_refire_a_claimed_slot()
 {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    let anchor = crate::util::unix_now() - 3600;
    core.store.save_task(&task, Some(anchor), None).unwrap();

    // The tick claims the due slot in the database, then its process stops before it can enqueue
    // or save the task. The claim must already be durable in both the column and the task copy.
    let now = crate::util::unix_now();
    let next = next_after_fire(&task.schedule, anchor, now)
        .unwrap()
        .unwrap();
    assert!(
        core.store
            .claim_task_slot(&task.id, anchor, Some(next))
            .unwrap()
    );
    assert!(
        !core
            .store
            .claim_task_slot(&task.id, anchor, Some(next))
            .unwrap(),
        "a replayed claim of the same slot is refused"
    );
    assert!(core.store.due_tasks(now).unwrap().is_empty());
    drop(core);

    // A restarted service reads the same next slot and fires nothing for the claimed one.
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let reopened = Core::open(config).unwrap();
    let stored = reopened.store.task(&task.id).unwrap();
    assert_eq!(
        stored
            .next_run_at
            .as_deref()
            .and_then(crate::util::parse_time),
        Some(next)
    );
    assert!(
        reopened
            .store
            .due_tasks(crate::util::unix_now())
            .unwrap()
            .is_empty()
    );
    reopened.run_due_tasks().await;
    assert!(
        reopened.task_runs(&task.id).unwrap().is_empty(),
        "the claimed slot is never fired again"
    );
}

#[tokio::test]
async fn editing_a_task_with_the_same_schedule_keeps_its_anchor_but_a_new_schedule_reanchors() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    let anchor = crate::util::unix_now() + 300;
    core.store.save_task(&task, Some(anchor), None).unwrap();

    let mut renamed = interval_task(&project.id);
    renamed.id = Some(task.id.clone());
    renamed.name = "Renamed".into();
    let kept = core.save_task(renamed, "user").unwrap();
    assert_eq!(
        kept.next_run_at
            .as_deref()
            .and_then(crate::util::parse_time),
        Some(anchor),
        "a name/prompt edit does not walk the interval later"
    );

    let mut changed = interval_task(&project.id);
    changed.id = Some(task.id.clone());
    changed.schedule.every_minutes = Some(10);
    let reanchored = core.save_task(changed, "user").unwrap();
    assert_ne!(
        reanchored
            .next_run_at
            .as_deref()
            .and_then(crate::util::parse_time),
        Some(anchor),
        "a changed schedule gets a fresh anchor from now"
    );
}

#[tokio::test]
async fn a_manual_run_before_the_next_slot_keeps_that_slot() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    let original = task.next_run_at.clone();
    assert!(
        core.run_task(&task.id).await.is_err(),
        "untrusted project refuses the firing"
    );
    let after = core.store.task(&task.id).unwrap();
    assert_eq!(
        after.next_run_at, original,
        "manual run keeps the upcoming slot"
    );
    assert_eq!(core.task_runs(&task.id).unwrap().len(), 1);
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
        model: task.model,
        permission_mode: task.permission_mode,
        schedule: task.schedule,
        prerequisite: None,
        crew_workflow: None,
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

#[tokio::test]
async fn a_late_manual_completion_cannot_restore_a_claimed_paused_or_deleted_task() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    let due = crate::util::parse_time(task.next_run_at.as_deref().unwrap()).unwrap();
    let next = due + 300;
    // Model the ordering at the await in fire_recorded: the manual firing has started,
    // then the clock advances and completes before the manual firing can settle.
    assert!(
        core.store
            .claim_task_slot(&task.id, due, Some(next))
            .unwrap()
    );
    let at = crate::util::now();
    core.store
        .record_task_status(&task.id, "started", Some(&at))
        .unwrap();
    core.store
        .record_task_status(&task.id, "manual finished", Some(&at))
        .unwrap();
    let stored = core.store.task(&task.id).unwrap();
    assert_eq!(stored.last_status, "manual finished");
    assert_eq!(
        stored
            .next_run_at
            .as_deref()
            .and_then(crate::util::parse_time),
        Some(next)
    );
    assert!(
        !core
            .store
            .claim_task_slot(&task.id, due, Some(next))
            .unwrap()
    );

    core.set_task_enabled(&task.id, false).unwrap();
    core.store
        .record_task_status(&task.id, "skipped", None)
        .unwrap();
    let paused = core.store.task(&task.id).unwrap();
    assert!(!paused.enabled);
    assert_eq!(paused.last_run_at, Some(at));
    assert!(paused.next_run_at.is_none());
    core.store.delete_task(&task.id).unwrap();
    core.store
        .record_task_status(&task.id, "late", None)
        .unwrap();
    assert!(matches!(
        core.store.task(&task.id),
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn delete_task_and_rotate_webhook_only_audit_existing_tasks() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let mut input = interval_task(&project.id);
    input.schedule.kind = "webhook".into();
    input.schedule.every_minutes = None;
    let task = core.save_task(input, "user").unwrap();
    let audits = |action| core.store.list_audit_by_action(action, None, 10).unwrap();

    assert!(matches!(
        core.delete_task("nonexistent", "alice"),
        Err(CoreError::NotFound(_))
    ));
    assert!(audits("task.delete").is_empty());

    assert!(matches!(
        core.rotate_webhook("nonexistent", "alice"),
        Err(CoreError::NotFound(_))
    ));
    assert!(audits("task.rotate_token").is_empty());

    let rotated = core.rotate_webhook(&task.id, "alice").unwrap();
    assert!(!rotated.token.is_empty());
    let rotations = audits("task.rotate_token");
    assert_eq!(rotations.len(), 1);
    assert_eq!(
        (rotations[0].actor.as_str(), rotations[0].target.as_str()),
        ("alice", task.id.as_str())
    );

    core.delete_task(&task.id, "bob").unwrap();
    let deletes = audits("task.delete");
    assert_eq!(deletes.len(), 1);
    assert_eq!(
        (deletes[0].actor.as_str(), deletes[0].target.as_str()),
        ("bob", task.id.as_str())
    );

    assert!(matches!(
        core.rotate_webhook(&task.id, "alice"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.delete_task(&task.id, "bob"),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(audits("task.rotate_token").len(), 1);
    assert_eq!(audits("task.delete").len(), 1);
}
