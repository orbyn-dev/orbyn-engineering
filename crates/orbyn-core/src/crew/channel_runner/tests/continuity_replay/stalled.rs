//! Trace (b): stalled goal worker; quiet/stall notices and checkpoint asks.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{AgUiEvent, BotSessionState};
use serde_json::json;

use super::super::wait_until;
use super::support::{
    ReplayPlan, backdate_worker, consecutive_wakes, lead_binding, setup, start_goal, worker_thread,
};

// Trace (b): stalled task.
#[tokio::test]
async fn a_stalled_goal_worker_gets_quiet_and_stall_notices_and_one_checkpoint_ask_per_episode() {
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> = Arc::new(|prompt| {
        if prompt.contains("REPLAY-STALL") {
            ReplayPlan::ProgressHold
        } else {
            ReplayPlan::Text("ok".into())
        }
    });
    let s = setup(plan, true, true, 20, 0, 600).await;
    let steps = json!([
        { "id": "T-controls", "title": "Update the shared controls", "kind": "work", "depends_on": [] },
        { "id": "T-check", "title": "Run the release checks", "kind": "check", "depends_on": ["T-controls"] },
        { "id": "T-review", "title": "Review the controls change", "kind": "review", "depends_on": ["T-controls"] }
    ]);
    let (goal_id, lead_run) = start_goal(&s, steps).await;
    let binding = lead_binding(&s, &lead_run);
    let reply = s
        .core
        .crew_delegate_tool(
            &binding,
            &json!({
                "bot": "backend",
                "prompt": "REPLAY-STALL work quietly on the controls",
                "goal_id": goal_id,
                "step_id": "T-controls",
                "reason": "Backend owns the shared controls."
            }),
        )
        .await
        .unwrap();
    let task_id = reply["task_id"].as_str().unwrap().to_owned();
    s.core.drain_project_queues(&s.project_id).await;
    let worker = wait_until(2400, Duration::from_millis(10), || {
        worker_thread(&s, "backend")
    })
    .await
    .expect("backend executing");
    wait_until(2400, Duration::from_millis(10), || {
        s.core
            .store
            .thread_event_tail(&worker, 200)
            .unwrap()
            .iter()
            .any(|row| {
                matches!(
                    &row.event,
                    AgUiEvent::ToolCallEnd { tool_call_id } if tool_call_id == "tool-progress"
                )
            })
            .then_some(())
    })
    .await
    .expect("the worker reported one progress step");

    // Ask 1 in the first quiet episode (quiet_secs=0, stall_secs=600 in this fixture).
    let first = s
        .core
        .crew_delegate_tool(
            &binding,
            &json!({
                "action": "checkpoint",
                "goal_id": goal_id,
                "step_id": "T-controls",
                "note": "Please report progress."
            }),
        )
        .await
        .unwrap();
    assert_eq!(first["deduplicated"].as_bool(), Some(false));
    assert_eq!(first["checkpoint"]["state"], "requested");
    assert_eq!(first["checkpoint"]["episode"], "stuck_quiet");
    assert_eq!(first["checkpoint"]["note"], "Please report progress.");
    assert_eq!(first["attempt_id"], task_id.as_str());
    // A second ask in the same attempt + episode is deduplicated: no second message is queued.
    let duplicate = s
        .core
        .crew_delegate_tool(
            &binding,
            &json!({ "action": "checkpoint", "goal_id": goal_id, "step_id": "T-controls" }),
        )
        .await
        .unwrap();
    assert_eq!(duplicate["deduplicated"].as_bool(), Some(true));
    assert_eq!(
        duplicate["checkpoint"]["requested_at"],
        first["checkpoint"]["requested_at"]
    );
    assert_eq!(s.core.store.list_queue(&worker).unwrap().len(), 1);
    assert_eq!(
        s.core
            .store
            .pending_crew_checkpoint_requests(&s.lead_id)
            .unwrap()
            .len(),
        1
    );
    assert!(
        s.core
            .store
            .list_queue(&worker)
            .unwrap()
            .iter()
            .any(|message| message.prompt.contains("<crew-checkpoint-request")),
        "the checkpoint ask was queued for the worker"
    );
    println!("TRACE_B ask1 episode=stuck_quiet deduplicated=false queue=1 pending=1");

    // The request never cancels, stops, restarts or reassigns the worker.
    let goal = s.core.store.crew_goal(&s.lead_id).unwrap().unwrap();
    assert_eq!(goal.state, "active");
    let attempt = goal
        .attempts
        .iter()
        .find(|attempt| attempt.task_id == task_id)
        .unwrap();
    assert_eq!(attempt.state, "running");
    assert!(attempt.superseded_at.is_none());
    assert_eq!(consecutive_wakes(&s.core, &s.lead_id), 0);
    assert!(s.core.store.list_queue(&s.lead_id).unwrap().is_empty());

    // No notice before the quiet review point; a quiet read reports `stuck_quiet`.
    let view = s.core.crew_thread_session(&s.lead_id).await.unwrap();
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "checkpoint_requested"),
        "a pending checkpoint is a monitoring notice"
    );
    backdate_worker(&s, &worker, &goal_id, "T-controls", 5);
    let view = s.core.crew_thread_session(&s.lead_id).await.unwrap();
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "stuck_quiet"),
        "five seconds of silence crosses the one-second fixture quiet point"
    );
    println!("TRACE_B idle_5s notices=checkpoint_requested,stuck_quiet (stall not yet)");
    assert!(
        view.notices
            .iter()
            .all(|notice| notice.code != "possible_stall"),
        "five seconds is below the ten-minute fixture stall point"
    );
    assert!(
        s.core.store.thread(&worker).unwrap().active_run.is_some(),
        "quiet never ends the worker run"
    );

    // A new progress step starts a new episode; past the stall point the ask is `possible_stall`.
    // Fixture shortcut: this progress event is appended straight to the worker thread (as is the
    // TextMessageEnd report below) so the stall threshold can be crossed without waiting; it does
    // not pass through RunManager/pump_events. The checkpoint ask itself is the real
    // `crew_delegate_tool(action="checkpoint")` path.
    for event in [
        AgUiEvent::ToolCallStart {
            tool_call_id: "tool-progress-2".into(),
            tool_call_name: "Read".into(),
        },
        AgUiEvent::ToolCallEnd {
            tool_call_id: "tool-progress-2".into(),
        },
    ] {
        s.core.store.append_thread_event(&worker, &event).unwrap();
    }
    backdate_worker(&s, &worker, &goal_id, "T-controls", 700);
    let view = s.core.crew_thread_session(&s.lead_id).await.unwrap();
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "possible_stall"),
        "past the stall threshold the session view reads possible_stall"
    );
    // The new progress event answered the first ask (`progress`), so only the new episode is
    // still pending; the first ask's queued message is not removed by acknowledgement.
    let stored = s.core.store.crew_checkpoint_requests(&s.lead_id).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].acknowledged_by.as_deref(), Some("progress"));
    assert_eq!(
        s.core
            .store
            .pending_crew_checkpoint_requests(&s.lead_id)
            .unwrap()
            .len(),
        0
    );
    let stall_ask = s
        .core
        .crew_delegate_tool(
            &binding,
            &json!({ "action": "checkpoint", "goal_id": goal_id, "step_id": "T-controls" }),
        )
        .await
        .unwrap();
    assert_eq!(stall_ask["deduplicated"].as_bool(), Some(false));
    assert_eq!(stall_ask["checkpoint"]["episode"], "possible_stall");
    assert_eq!(s.core.store.list_queue(&worker).unwrap().len(), 2);
    let stored = s.core.store.crew_checkpoint_requests(&s.lead_id).unwrap();
    assert_eq!(stored.len(), 2);
    assert!(stored[1].acknowledged_at.is_none());
    assert_eq!(
        s.core
            .store
            .pending_crew_checkpoint_requests(&s.lead_id)
            .unwrap()
            .len(),
        1
    );
    println!(
        "TRACE_B ask2 episode=possible_stall deduplicated=false queue=2 pending=1 first_ack=progress"
    );

    // A real worker report after the asks acknowledges them; nothing was fabricated.
    // Fixture shortcut: the report is a direct thread-event append (see the progress note above).
    s.core
        .store
        .append_thread_event(
            &worker,
            &AgUiEvent::TextMessageEnd {
                message_id: "progress-report".into(),
            },
        )
        .unwrap();
    let view = s.core.crew_thread_session(&s.lead_id).await.unwrap();
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.code == "checkpoint_acknowledged" && notice.tone == "neutral"),
        "a real worker report acknowledges the pending checkpoint"
    );
    assert!(
        s.core
            .store
            .pending_crew_checkpoint_requests(&s.lead_id)
            .unwrap()
            .is_empty()
    );
    let stored = s.core.store.crew_checkpoint_requests(&s.lead_id).unwrap();
    assert!(
        stored
            .iter()
            .all(|request| request.acknowledged_at.is_some())
    );
    assert_eq!(stored[0].acknowledged_by.as_deref(), Some("progress"));
    assert_eq!(stored[1].acknowledged_by.as_deref(), Some("report"));
    assert_eq!(
        s.core
            .crew_thread_bots(&s.lead_id)
            .unwrap()
            .bots
            .into_iter()
            .find(|bot| bot.bot_id == "backend")
            .unwrap()
            .state,
        BotSessionState::Executing,
        "the stalled worker is still running, never cancelled"
    );
    println!(
        "TRACE_B ack=report,progress bot_state=Executing run_state=Running goal=active no_wake"
    );
    s.core.runs.shutdown().await;
}
