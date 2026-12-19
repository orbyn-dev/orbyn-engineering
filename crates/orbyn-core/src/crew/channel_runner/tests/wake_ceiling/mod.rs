//! Behavioural wake-cap proof: the configured `chief_wake_ceiling` caps real automatic batch
//! wakes independently of the per-task turn window.

use orbyn_contracts::{ProjectCrewProfile, ProjectCrewProfileState, RunState};
use serde_json::json;

use super::wake_parent::{project_for, save_wake_profile};
use super::{NewThread, TempDir, stub_core};
use crate::crew::channel_wake::BotWakeOutcome;
use crate::store::Admission;

#[tokio::test]
async fn configured_chief_ceiling_caps_real_automatic_batch_wakes() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_id = project_for(&core);
    // A generous per-task turn window must not raise the wake ceiling.
    let profile = save_wake_profile(&core, &project_id, 20, Some(1)).await;
    assert_eq!(profile.turn_budget, 20);
    assert_eq!(profile.chief_wake_ceiling, Some(1));
    let cap = core.max_consecutive_wakes_for_project(&project_id);
    assert_eq!(cap, 1);

    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    // Hold the lead's thread busy so each wake note stays queued for inspection instead of
    // starting a model turn during the test.
    let held = core
        .store
        .admit_run(Admission {
            thread_id: &parent.id,
            prompt: "held lead turn",
            actor: "test",
        })
        .unwrap();

    let outcome = |task: &str| BotWakeOutcome {
        review_notice: None,
        bot_id: "builder".into(),
        bot_name: "Builder".into(),
        task_id: task.into(),
        status: "Done".into(),
        summary: Some("done".into()),
        error: None,
    };
    let wakes = || {
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .consecutive_wakes_for(&parent.id)
    };

    // Batch 1: the first settlement under the ceiling of 1 produces one wake.
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "run-p1", "task-a");
        reg.wake
            .on_parent_run_ended(&parent.id, "run-p1", RunState::Completed, cap);
    }
    core.record_cos_wake_outcome(&parent.id, &project_id, outcome("task-a"));
    assert_eq!(wakes(), 1);
    let queued = core.store.list_queue(&parent.id).unwrap();
    assert_eq!(queued.len(), 1, "first batch must enqueue one wake note");
    assert!(
        queued[0].prompt.contains("<crew-bot-results") && queued[0].prompt.contains("task-a"),
        "{}",
        queued[0].prompt
    );

    // Batch 2: the same ceiling suppresses the next automatic wake; the generous turn
    // window cannot stand in for it.
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "run-p2", "task-b");
        reg.wake
            .on_parent_run_ended(&parent.id, "run-p2", RunState::Completed, cap);
    }
    core.record_cos_wake_outcome(&parent.id, &project_id, outcome("task-b"));
    assert_eq!(
        wakes(),
        1,
        "a ceiling of 1 must not allow a second automatic wake"
    );
    let queued = core.store.list_queue(&parent.id).unwrap();
    assert_eq!(queued.len(), 1, "the capped batch must not enqueue a wake");
    assert!(!queued[0].prompt.contains("task-b"), "{}", queued[0].prompt);

    // A person's message resets the ceiling, so the next automatic wake can run again.
    core.note_crew_human_message(&parent.id);
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent.id, "run-p3", "task-c");
        reg.wake
            .on_parent_run_ended(&parent.id, "run-p3", RunState::Completed, cap);
    }
    core.record_cos_wake_outcome(&parent.id, &project_id, outcome("task-c"));
    assert_eq!(wakes(), 1);
    let queued = core.store.list_queue(&parent.id).unwrap();
    assert_eq!(queued.len(), 2, "a human message resets the ceiling");
    assert!(queued[1].prompt.contains("task-c"), "{}", queued[1].prompt);

    core.store
        .finish_run(&held.id, RunState::Completed, None)
        .unwrap();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn legacy_profile_get_and_wake_cap_use_migrated_ceiling_and_save_pins_it() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_id = project_for(&core);
    let legacy: ProjectCrewProfile = serde_json::from_value(json!({
        "project_id": project_id.clone(),
        "state": "ready",
        "roster": [{
            "id": "builder",
            "name": "Builder",
            "role": "builder",
            "face_shape": "squircle",
            "face_color": "#4F8EF7",
            "provider": "alpha",
            "model": "default",
            "effort": "medium",
            "enabled": true
        }],
        "max_parallel_bots": 4,
        "turn_budget": 40,
        "cleanup_worktrees": true,
        "max_depth": 1
    }))
    .unwrap();
    assert_eq!(legacy.chief_wake_ceiling, None);
    core.store
        .save_project_crew_profile(&legacy, "test")
        .unwrap();

    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(profile.state, ProjectCrewProfileState::Ready);
    assert_eq!(profile.turn_budget, 40);
    assert_eq!(profile.chief_wake_ceiling, None);
    assert_eq!(profile.effective_chief_wake_ceiling(), 40);
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 40);

    // Saving a changed bot window with the field omitted keeps the pinned ceiling of 40.
    let saved = save_wake_profile(&core, &project_id, 10, None).await;
    assert_eq!(saved.turn_budget, 10);
    assert_eq!(saved.chief_wake_ceiling, Some(40));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 40);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn new_profile_saved_without_ceiling_pins_independent_default_twenty() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_id = project_for(&core);

    let saved = save_wake_profile(&core, &project_id, 10, None).await;
    assert_eq!(saved.turn_budget, 10);
    assert_eq!(saved.chief_wake_ceiling, Some(20));
    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(profile.chief_wake_ceiling, Some(20));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 20);

    core.runs.shutdown().await;
}
