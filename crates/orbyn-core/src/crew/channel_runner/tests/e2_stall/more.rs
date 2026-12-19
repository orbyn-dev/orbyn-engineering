//! E2 exemptions for non-goal channel workers. Direct @bot/human work carries origin Human in the
//! active channel entry and is excluded before any ask/pause; formal Crew/review lanes have no
//! channel active entry. Deterministic explicit-now evaluations; the bounded timer is the same
//! schedule_timer path paused-time-tested for goal attempts in timer.rs.
use orbyn_contracts::{AgUiEvent, BotSessionState, DelegationOrigin};
use serde_json::json;

use super::*;
use crate::util::unix_now;

#[tokio::test]
async fn non_goal_queued_acquiring_and_ci_wait_are_exempt() {
    let queued = channel_fixture(DelegationOrigin::ChiefOfStaff, "queued").await;
    three_failures(&queued, "q", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&queued.core, &queued.worker, unix_now()).await);
    assert_eq!(requests(&queued).len(), 0);
    assert_eq!(bot(&queued).state, BotSessionState::Queued);

    let acquiring = channel_fixture(DelegationOrigin::ChiefOfStaff, "acquiring").await;
    three_failures(&acquiring, "a", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&acquiring.core, &acquiring.worker, unix_now()).await);
    assert_eq!(requests(&acquiring).len(), 0);
    assert_eq!(bot(&acquiring).state, BotSessionState::Acquiring);

    let ci = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    ci.core
        .crew
        .channels
        .record_bot_status_progress(&ci.parent, "builder", "Waiting for CI run-1");
    three_failures(&ci, "ci", "{\"cmd\":\"false\"}");
    let quiet = ci.core.config.crew_quiet_secs.max(1);
    let stall = ci.core.config.crew_stall_secs.max(quiet);
    assert!(!evaluate(&ci.core, &ci.worker, unix_now() + stall + quiet + 1).await);
    assert_eq!(
        requests(&ci).len(),
        0,
        "CI delivery wait is never asked or paused over"
    );
    assert_eq!(bot(&ci).state, BotSessionState::Executing);
}

#[tokio::test]
async fn non_goal_open_call_polling_running_job_and_approval_are_exempt_or_cleared() {
    let open = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    append(
        &open,
        AgUiEvent::ToolCallStart {
            tool_call_id: "open-e2".into(),
            tool_call_name: "Bash".into(),
        },
    );
    assert!(!evaluate(&open.core, &open.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&open).len(), 0);

    let polling = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    three_failures(&polling, "p", "{\"cmd\":\"false\"}");
    append(
        &polling,
        AgUiEvent::ToolCallStart {
            tool_call_id: "poll-e2".into(),
            tool_call_name: "orbyn_thread_wait".into(),
        },
    );
    append(
        &polling,
        AgUiEvent::ToolCallEnd {
            tool_call_id: "poll-e2".into(),
        },
    );
    append(
        &polling,
        AgUiEvent::Custom {
            name: "tool.outcome".into(),
            value: json!({"toolCallId": "poll-e2", "outcome": "success"}),
        },
    );
    let quiet = polling.core.config.crew_quiet_secs.max(1);
    let stall = polling.core.config.crew_stall_secs.max(quiet);
    assert!(
        !evaluate(
            &polling.core,
            &polling.worker,
            unix_now() + stall + quiet + 1
        )
        .await
    );
    assert_eq!(
        requests(&polling).len(),
        0,
        "successful polling wait resets and exempts"
    );

    let running_job = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    append(
        &running_job,
        AgUiEvent::Custom {
            name: "background.task.started".into(),
            value: json!({"taskId": "bg-e2", "title": "build"}),
        },
    );
    three_failures(&running_job, "j", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&running_job.core, &running_job.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&running_job).len(), 0);

    let approval = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    three_failures(&approval, "ap", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&approval.core, &approval.worker, unix_now()).await);
    assert_eq!(requests(&approval).len(), 1);
    approval
        .core
        .crew_channel_observe_approval(&approval.worker, true);
    assert!(
        !approval
            .core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .stall_episodes
            .contains_key(&approval.task)
    );
    assert!(!evaluate(&approval.core, &approval.worker, unix_now() + 10_000).await);
    assert_eq!(requests(&approval).len(), 1);
    assert_eq!(bot(&approval).state, BotSessionState::Executing);
    approval
        .core
        .crew_channel_observe_approval(&approval.worker, false);
    assert!(!evaluate(&approval.core, &approval.worker, unix_now() + 10_000).await);
    assert_eq!(
        requests(&approval).len(),
        1,
        "approval clear reuses the pending ask"
    );
    assert_eq!(bot(&approval).state, BotSessionState::Executing);
    approval.core.note_crew_human_message(&approval.parent);
    approval.core.crew.channels.pause_bot_task(
        &approval.parent,
        "builder",
        &approval.task,
        "Stopped".into(),
        None,
        None,
    );
    assert!(!evaluate(&approval.core, &approval.worker, unix_now() + 20_000).await);
    assert_eq!(bot(&approval).state, BotSessionState::Paused);
    assert_eq!(requests(&approval).len(), 1);
}

#[tokio::test]
async fn non_goal_session_view_reports_the_durable_ask_and_one_active_notice() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    three_failures(&f, "view", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    let view = f.core.crew_thread_session(&f.parent).await.unwrap();
    let worker = view
        .workers
        .iter()
        .find(|worker| worker.worker_thread_id.as_deref() == Some(f.worker.as_str()))
        .expect("non-goal worker row");
    let checkpoint = worker
        .checkpoint
        .as_ref()
        .expect("durable ask on non-goal worker");
    assert_eq!(checkpoint.state, "requested");
    assert_eq!(checkpoint.episode, "repeated_failure");
    let requested: Vec<_> = view
        .notices
        .iter()
        .filter(|notice| notice.code == "checkpoint_requested")
        .collect();
    assert_eq!(requested.len(), 1, "{:?}", view.notices);
    assert_eq!(requested[0].attempt_id.as_deref(), Some(f.task.as_str()));
    assert_eq!(
        requested[0].worker_thread_id.as_deref(),
        Some(f.worker.as_str())
    );
    let repeats: Vec<_> = view
        .notices
        .iter()
        .filter(|notice| notice.code == "repeat_calls")
        .collect();
    assert_eq!(
        repeats.len(),
        1,
        "3/5/8 stays one active notice: {:?}",
        view.notices
    );
    assert_eq!(repeats[0].bot_id.as_deref(), Some("builder"));
}

#[tokio::test]
async fn long_quiet_run_keeps_an_open_tool_start_before_the_event_tail_exempt() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    append(
        &f,
        AgUiEvent::ToolCallStart {
            tool_call_id: "old-open".into(),
            tool_call_name: "Bash".into(),
        },
    );
    for _ in 0..5_050 {
        append(
            &f,
            AgUiEvent::Custom {
                name: "tool.heartbeat".into(),
                value: json!({"elapsed_secs": 1}),
            },
        );
    }
    assert!(!evaluate(&f.core, &f.worker, unix_now() + 10_000).await);
    assert_eq!(
        requests(&f).len(),
        0,
        "an open tool call older than the 5,000-event tail must still exempt"
    );
    assert_eq!(bot(&f).state, BotSessionState::Executing);
}

#[tokio::test]
async fn old_open_tool_start_before_latest_run_start_does_not_exempt() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    append(
        &f,
        AgUiEvent::ToolCallStart {
            tool_call_id: "old-run-open".into(),
            tool_call_name: "Bash".into(),
        },
    );
    append(
        &f,
        AgUiEvent::RunStarted {
            thread_id: f.worker.clone(),
            run_id: "run-2".into(),
        },
    );
    three_failures(&f, "new", "{\"cmd\":\"false\"}");
    assert!(!evaluate(&f.core, &f.worker, unix_now()).await);
    assert_eq!(
        requests(&f).len(),
        1,
        "the old run's unmatched tool start must not exempt the latest run"
    );
}
