//! Per-launch execution policy snapshots: a mid-run profile edit never changes the active run,
//! while the next launch uses the current policy.

use std::sync::Arc;

use orbyn_contracts::{
    BotSessionState, CrewExecutionMode, CrewExecutionPolicy, EXECUTION_POLICY_VERSION,
};

use super::{
    RunPlan, TempDir, UsageDriver, continue_task, dispatch, register_usage_driver,
    save_mode_profile, setup, wait_for_bot_state, wait_for_driver_started, wait_for_step,
};

#[tokio::test]
async fn finite_launch_keeps_its_window_when_profile_switches_to_continuous() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![
        RunPlan::steps(25),
        RunPlan::steps(25),
    ]));
    register_usage_driver(&core, &driver);
    let profile = save_mode_profile(&core, &project_id, CrewExecutionMode::Finite, 20).await;
    assert_eq!(
        profile.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );

    // Hold the launch before its first reported step so the profile edit happens mid-run.
    let start_gate = driver.start_gate();
    let task_id = dispatch(&core, &parent_id, &profile, "snapshot finite launch");
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    let waiting = wait_for_step(&core, &task_id, 0).await;
    assert_eq!(waiting.step_count, 0);

    let mut edited = profile.clone();
    edited.execution_policy = Some(CrewExecutionPolicy {
        version: EXECUTION_POLICY_VERSION,
        mode: CrewExecutionMode::Continuous,
    });
    let continuous = core
        .crew_save_project_profile(&project_id, edited)
        .await
        .unwrap();
    assert_eq!(
        continuous.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    start_gate.send(()).unwrap();

    // The active run keeps the finite policy captured at launch and pauses at its window.
    wait_for_bot_state(
        &core,
        &parent_id,
        BotSessionState::Paused,
        "Stopped · turn budget",
    )
    .await;

    // The next launch follows the current continuous profile and finishes 25 steps.
    continue_task(&core, &parent_id, &project_id, &continuous, &task_id);
    core.drain_project_queues(&project_id).await;
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(driver.started(), 2);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn continuous_launch_keeps_running_and_forced_prior_turns_pause_next_finite_launch() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::steps(25)]));
    register_usage_driver(&core, &driver);
    let profile = save_mode_profile(&core, &project_id, CrewExecutionMode::Continuous, 20).await;
    assert_eq!(
        profile.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );

    let start_gate = driver.start_gate();
    let finish_gate = driver.finish_gate();
    let task_id = dispatch(&core, &parent_id, &profile, "snapshot continuous launch");
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    let waiting = wait_for_step(&core, &task_id, 0).await;
    assert_eq!(waiting.step_count, 0);

    // Edit the stored profile to finite while the continuous launch is still active.
    let mut edited = profile.clone();
    edited.execution_policy = Some(CrewExecutionPolicy::default());
    let finite = core
        .crew_save_project_profile(&project_id, edited)
        .await
        .unwrap();
    assert_eq!(
        finite.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );
    assert_eq!(waiting.execution_policy.mode, CrewExecutionMode::Continuous);
    start_gate.send(()).unwrap();

    let snapshot = wait_for_step(&core, &task_id, 25).await;
    assert_eq!(snapshot.step_count, 25);
    assert!(!snapshot.turn_budget_hit);
    assert_eq!(snapshot.turn_budget, 20);
    assert_eq!(
        snapshot.execution_policy.mode,
        CrewExecutionMode::Continuous
    );
    finish_gate.send(()).unwrap();
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(driver.started(), 1);

    // Constructed admission check, not a natural path: force 20 prior turns on the next task so
    // the finite admission gate (prior_turns >= turn_budget) is observed without an engine start.
    // The natural next launch (new task, prior_turns 0) is
    // natural_next_launch_after_continuous_switch_starts_finite_and_hits_the_window.
    let second_task = dispatch(&core, &parent_id, &finite, "next finite launch");
    for _ in 0..20 {
        core.crew
            .channels
            .record_task_turn_started(&parent_id, &second_task);
    }
    assert_eq!(
        core.crew.channels.task_turns_used(&parent_id, &second_task),
        20
    );
    core.drain_project_queues(&project_id).await;
    wait_for_bot_state(
        &core,
        &parent_id,
        BotSessionState::Paused,
        "Stopped · turn budget",
    )
    .await;
    assert_eq!(
        driver.started(),
        1,
        "the finite admission pause must not launch an engine"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn natural_next_launch_after_continuous_switch_starts_finite_and_hits_the_window() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![
        RunPlan::steps(25),
        RunPlan::paused_at(25, 20),
    ]));
    register_usage_driver(&core, &driver);
    let profile = save_mode_profile(&core, &project_id, CrewExecutionMode::Continuous, 20).await;

    // First launch: continuous, 25 steps, completes. Its launch records turns_used = 1.
    let first_task = dispatch(&core, &parent_id, &profile, "continuous first launch");
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(
        core.crew.channels.task_turns_used(&parent_id, &first_task),
        1
    );

    // Switch the profile to finite, then dispatch a new task the normal way: a new task id has
    // prior_turns = 0 at admission and its launch records turns_used = 1.
    let mut edited = profile.clone();
    edited.execution_policy = Some(CrewExecutionPolicy::default());
    let finite = core
        .crew_save_project_profile(&project_id, edited)
        .await
        .unwrap();
    assert_eq!(
        finite.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );

    let second_task = dispatch(&core, &parent_id, &finite, "natural next finite launch");
    assert_eq!(
        core.crew.channels.task_turns_used(&parent_id, &second_task),
        0
    );
    let step_gate = driver.step_gate();
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 2).await;

    // The finite launch starts (prior_turns 0 < 20). With turns_used = 1 and
    // effective_turns = turns_used + step_count - 1, 20 reported steps equal the saved window
    // and the 21st crosses it. This is the real path for a new delegation; the earlier
    // prior=1/turns_used=2/step-20 case needs relaunching the same completed task.
    let at_20 = wait_for_step(&core, &second_task, 20).await;
    assert_eq!(at_20.step_count, 20);
    assert!(!at_20.turn_budget_hit);
    assert_eq!(at_20.turn_budget, 20);
    assert_eq!(at_20.execution_policy.mode, CrewExecutionMode::Finite);
    let bots = core.crew_thread_bots(&parent_id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_ne!(builder.status_label, "Stopped · turn budget");

    step_gate.send(()).unwrap();
    wait_for_bot_state(
        &core,
        &parent_id,
        BotSessionState::Paused,
        "Stopped · turn budget",
    )
    .await;
    assert_eq!(driver.started(), 2);

    core.runs.shutdown().await;
}
