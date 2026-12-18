//! Continuous policy: a long productive run keeps working past 20 and 100 steps, while
//! human stop controls still end it.

use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, BotSessionState, CrewExecutionMode, RunState, ThreadChannelState,
};

use super::{
    RunPlan, TempDir, UsageDriver, dispatch, register_usage_driver, save_mode_profile, setup,
    wait_for_bot_state, wait_for_driver_started, wait_for_run_state, wait_for_step,
};

#[tokio::test]
async fn continuous_run_crosses_twenty_and_one_hundred_steps_without_window_pause() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::paused_at(101, 25)]));
    register_usage_driver(&core, &driver);

    let mut profile =
        save_mode_profile(&core, &project_id, CrewExecutionMode::Continuous, 20).await;
    profile.chief_wake_ceiling = Some(31);
    let profile = core
        .crew_save_project_profile(&project_id, profile)
        .await
        .unwrap();
    assert_eq!(
        profile.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    assert_eq!(profile.turn_budget, 20);
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 31);

    let step_gate = driver.step_gate();
    let finish_gate = driver.finish_gate();
    let task_id = dispatch(&core, &parent_id, &profile, "continuous 101-step task");
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;

    // Crossing 20 and then 100 productive steps never hits or cancels the window.
    let at_25 = wait_for_step(&core, &task_id, 25).await;
    assert_eq!(at_25.step_count, 25);
    assert!(!at_25.turn_budget_hit);
    assert_eq!(at_25.turn_budget, 20);
    assert_eq!(at_25.execution_policy.mode, CrewExecutionMode::Continuous);
    let bots = core.crew_thread_bots(&parent_id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_ne!(builder.state, BotSessionState::Paused);
    assert_ne!(builder.status_label, "Stopped · turn budget");
    step_gate.send(()).unwrap();

    let at_101 = wait_for_step(&core, &task_id, 101).await;
    assert_eq!(at_101.step_count, 101);
    assert!(!at_101.turn_budget_hit);
    assert_eq!(at_101.execution_policy.mode, CrewExecutionMode::Continuous);
    let run_id = core
        .store
        .thread(&at_101.child_id)
        .unwrap()
        .active_run
        .unwrap()
        .id;
    finish_gate.send(()).unwrap();
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    wait_for_run_state(&core, &run_id, RunState::Completed).await;

    // Every productive step was still counted and its usage event recorded in the child log.
    let events = core.store.events_after(&at_101.child_id, 0, 300).unwrap();
    let usage_events = events
        .iter()
        .filter(|row| matches!(&row.event, AgUiEvent::Custom { name, .. } if name == "usage"))
        .count();
    assert_eq!(usage_events, 101, "all 101 usage reports must be recorded");
    let bot = core
        .crew_thread_bots(&parent_id)
        .unwrap()
        .bots
        .into_iter()
        .find(|b| b.bot_id == "builder")
        .unwrap();
    assert_eq!(bot.last_summary.as_deref(), Some("usage steps complete"));

    // The wake ceiling and the saved turn window are untouched by a continuous run.
    let after = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(after.turn_budget, 20);
    assert_eq!(after.chief_wake_ceiling, Some(31));
    assert_eq!(
        after.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 31);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn human_stop_ends_a_continuous_run() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::steps(25)]));
    register_usage_driver(&core, &driver);
    let profile = save_mode_profile(&core, &project_id, CrewExecutionMode::Continuous, 20).await;

    let _finish_gate = driver.finish_gate();
    let task_id = dispatch(&core, &parent_id, &profile, "continuous stop task");
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    let active = wait_for_step(&core, &task_id, 25).await;
    assert_eq!(active.step_count, 25);
    assert!(!active.turn_budget_hit);
    let run_id = core
        .store
        .thread(&active.child_id)
        .unwrap()
        .active_run
        .unwrap()
        .id;

    let bots = core.crew_stop_thread_bot(&parent_id, "builder").unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_eq!(builder.state, BotSessionState::Paused);
    assert_eq!(builder.status_label, "Stopped");
    assert!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .is_empty()
    );
    wait_for_run_state(&core, &run_id, RunState::Cancelled).await;
    assert_eq!(driver.started(), 1);

    let after = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(after.turn_budget, 20);
    assert_eq!(after.chief_wake_ceiling, Some(20));
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 20);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn stop_all_ends_a_continuous_run() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::steps(25)]));
    register_usage_driver(&core, &driver);
    let profile = save_mode_profile(&core, &project_id, CrewExecutionMode::Continuous, 20).await;

    let _finish_gate = driver.finish_gate();
    let task_id = dispatch(&core, &parent_id, &profile, "continuous stop-all task");
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    let active = wait_for_step(&core, &task_id, 25).await;
    assert_eq!(active.step_count, 25);
    assert!(!active.turn_budget_hit);
    let run_id = core
        .store
        .thread(&active.child_id)
        .unwrap()
        .active_run
        .unwrap()
        .id;

    let bots = core.crew_stop_all_thread_bots(&parent_id).unwrap();
    assert_eq!(bots.state, ThreadChannelState::Idle);
    assert!(
        bots.bots
            .iter()
            .all(|b| b.state != BotSessionState::Executing),
        "no bot may remain executing after stop-all"
    );
    assert!(bots.bots.iter().all(|b| b.active_task_id.is_none()));
    assert!(
        core.crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .is_empty()
    );
    wait_for_run_state(&core, &run_id, RunState::Cancelled).await;
    assert_eq!(driver.started(), 1);

    core.runs.shutdown().await;
}

#[tokio::test]
async fn continuous_admission_skips_the_turn_window_with_twenty_prior_turns() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::steps(1)]));
    register_usage_driver(&core, &driver);
    let profile = save_mode_profile(&core, &project_id, CrewExecutionMode::Continuous, 20).await;

    // Record 20 prior turns before the launch: a finite launch would pause at admission here.
    let task_id = dispatch(
        &core,
        &parent_id,
        &profile,
        "continuous admission with prior turns",
    );
    for _ in 0..20 {
        core.crew
            .channels
            .record_task_turn_started(&parent_id, &task_id);
    }
    assert_eq!(core.crew.channels.task_turns_used(&parent_id, &task_id), 20);

    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(
        driver.started(),
        1,
        "continuous admission must launch despite prior_turns >= turn_budget"
    );
    let bots = core.crew_thread_bots(&parent_id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_ne!(builder.status_label, "Stopped · turn budget");
    assert_eq!(
        builder.last_summary.as_deref(),
        Some("usage steps complete")
    );

    let after = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(after.turn_budget, 20);
    assert_eq!(
        after.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );

    core.runs.shutdown().await;
}
