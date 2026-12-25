//! Per-launch continuous execution snapshots: profile edits mid-run never interrupt an active run
//! and legacy profiles without an execution_policy field run continuously past the old window.

use std::sync::Arc;

use orbyn_contracts::{BotSessionState, CrewExecutionMode};

use super::{
    RunPlan, TempDir, UsageDriver, dispatch, legacy_ready_profile, register_usage_driver,
    save_mode_profile, setup, wait_for_bot_state, wait_for_driver_started, wait_for_step,
};

#[tokio::test]
async fn continuous_launch_completes_past_twenty_steps_even_when_profile_edited_mid_run() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::steps(25)]));
    register_usage_driver(&core, &driver);
    let profile = save_mode_profile(&core, &project_id, CrewExecutionMode::Continuous, 20).await;

    let start_gate = driver.start_gate();
    let finish_gate = driver.finish_gate();
    let task_id = dispatch(&core, &parent_id, &profile, "snapshot continuous launch");
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    let waiting = wait_for_step(&core, &task_id, 0).await;
    assert_eq!(waiting.step_count, 0);
    assert_eq!(waiting.execution_policy.mode, CrewExecutionMode::Continuous);

    // Edit the stored profile's wake ceiling while the launch is active.
    let mut edited = profile.clone();
    edited.chief_wake_ceiling = Some(35);
    let saved = core
        .crew_save_project_profile(&project_id, edited)
        .await
        .unwrap();
    assert_eq!(
        saved.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    start_gate.send(()).unwrap();

    let snapshot = wait_for_step(&core, &task_id, 25).await;
    assert_eq!(snapshot.step_count, 25);
    assert_eq!(snapshot.turn_budget, 20);
    assert_eq!(
        snapshot.execution_policy.mode,
        CrewExecutionMode::Continuous
    );
    finish_gate.send(()).unwrap();
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(driver.started(), 1);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn legacy_profile_without_policy_runs_continuously_past_old_window() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::steps(25)]));
    register_usage_driver(&core, &driver);

    let legacy = legacy_ready_profile(&project_id);
    assert_eq!(legacy.execution_policy, None);
    core.store
        .save_project_crew_profile(&legacy, "test")
        .unwrap();
    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(
        profile.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );

    let _task_id = dispatch(&core, &parent_id, &profile, "legacy continuous task");
    core.drain_project_queues(&project_id).await;
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(driver.started(), 1);
    let bots = core.crew_thread_bots(&parent_id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_eq!(
        builder.last_summary.as_deref(),
        Some("usage steps complete")
    );

    core.runs.shutdown().await;
}
