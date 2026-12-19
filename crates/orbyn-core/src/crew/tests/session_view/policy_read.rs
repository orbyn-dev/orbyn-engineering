//! P0 goal pause/stop read on the real bots response.

use super::super::replay::{arc, board, claim_step, lighthouse, start_attempt};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::Turn;
use orbyn_contracts::{BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewStopCode};

#[tokio::test]
async fn bots_response_maps_closed_goal_pause_and_human_stop_reads() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    let bots = w.core.crew_thread_bots(&w.lead).unwrap();
    // No stored profile: the read falls back to the new-profile default, continuous v1.
    let policy = bots.policy.expect("default project policy read");
    assert_eq!(
        policy.effective_policy.mode,
        orbyn_contracts::CrewExecutionMode::Continuous
    );
    assert_eq!(
        policy.saved_policy.as_ref().map(|p| p.mode.clone()),
        Some(orbyn_contracts::CrewExecutionMode::Continuous)
    );
    assert!(!policy.fallback);
    assert_eq!(policy.turn_budget, 20);
    assert_eq!(policy.chief_wake_ceiling, 20);
    let status = bots.goal_status.expect("goal status read");
    assert_eq!(status.state, "active");
    assert_eq!(status.pause_code, None);
    assert_eq!(status.stop_code, None);

    w.core
        .store
        .control_crew_goal(
            &w.lead,
            &goal.id,
            "pause",
            Some("wake_ceiling_reached: the Chief wake ceiling was reached."),
        )
        .unwrap();
    let paused = w.core.crew_thread_bots(&w.lead).unwrap();
    let status = paused.goal_status.expect("paused goal status");
    assert_eq!(status.state, "paused");
    assert_eq!(status.pause_code, Some(CrewStopCode::WakeCeilingReached));
    assert_eq!(status.stop_code, None);

    w.core
        .store
        .control_crew_goal(&w.lead, &goal.id, "resume", None)
        .unwrap();
    claim_step(&w, &goal.id, "T-docs", "t-docs").unwrap();
    start_attempt(&w, "t-docs");
    w.core
        .store
        .control_crew_goal(&w.lead, &goal.id, "stop", None)
        .unwrap();
    let stopped = w.core.crew_thread_bots(&w.lead).unwrap();
    let status = stopped.goal_status.expect("stopped goal status");
    assert_eq!(status.state, "stopped");
    assert_eq!(status.stop_code, Some(CrewStopCode::StoppedByYou));
    assert_eq!(status.pause_code, None);
    let goal = stopped.goal.expect("goal record");
    assert!(
        goal.attempts.iter().any(|a| a
            .evidence
            .as_deref()
            .is_some_and(|e| e.contains("Stopped by the person running this goal."))),
        "stopped_by_you is backed by the stored human-stop evidence"
    );
}

#[tokio::test]
async fn session_view_does_not_upgrade_stop_code_from_mismatched_goal_attempt_task() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    claim_step(&w, &goal.id, "T-docs", "t-docs").unwrap();
    start_attempt(&w, "t-docs");
    w.core
        .store
        .control_crew_goal(&w.lead, &goal.id, "stop", None)
        .unwrap();

    // A different channel task for the same bot (`U2`) is paused without human-stop evidence;
    // its `stop_code` must stay `Stopped` and never inherit `StoppedByYou` from `t-docs`.
    let project_id = w.core.store.thread(&w.lead).unwrap().project_id;
    let profile = w.core.crew_project_profile(&project_id).await.unwrap();
    let bot = CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: "U2".into(),
        name: "U2".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
    };
    let (new_task_id, snap, _) = w
        .core
        .crew
        .channels
        .dispatch_bot_delegation(&w.lead, &profile, &bot, "fresh direct work", Vec::new(), 0)
        .unwrap();
    assert_ne!(new_task_id, "t-docs");
    // Move the session off the queue so stopping it keeps its own active task id visible.
    w.core.crew.bot_drain.try_acquire(&w.lead, "U2", 4).unwrap();
    let _ = w.core.crew.channels.pause_bot_task(
        &w.lead,
        "U2",
        &new_task_id,
        "Stopped".into(),
        None,
        None,
    );
    assert_eq!(snap.bot_id, "U2");

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    let builder = view
        .workers
        .iter()
        .find(|worker| worker.bot_id == "U2")
        .expect("U2 worker");
    assert_eq!(builder.task_id.as_deref(), Some(new_task_id.as_str()));
    assert_eq!(builder.stop_code, Some(CrewStopCode::Stopped));
}
