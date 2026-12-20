//! Trace (a): productive long channel task crossing the twenty-step window.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use orbyn_contracts::{
    BotSessionState, CrewThreadMode, DirectBotAction, DirectBotMessageRequest,
    DirectBotMessageStatus, RunState, ThreadPostRequest, ThreadRouteTarget,
};
use serde_json::json;
use tokio::sync::Notify;

use super::super::wait_until;
use super::support::{
    ReplayPlan, active_snapshot, bot_results, consecutive_wakes, effective_turns,
    has_pending_batches, lead_binding, ledger_rows, parent_texts, setup, worker_thread,
};
use crate::store::Admission;

// Trace (a): productive long task.
#[tokio::test]
async fn a_productive_long_task_pauses_at_the_twenty_step_window_and_continue_resets_it() {
    let first_release = Arc::new(Notify::new());
    let second_release = Arc::new(Notify::new());
    let (g1, g2) = (first_release.clone(), second_release.clone());
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> = Arc::new(move |prompt| {
        if prompt.contains("REPLAY-LONG") {
            ReplayPlan::UsageBoundary {
                before: 20,
                release: g1.clone(),
                after: 1,
            }
        } else if prompt.contains("continue") {
            ReplayPlan::UsageHold {
                steps: 20,
                gate: g2.clone(),
                text: "Resumed work finished.".into(),
            }
        } else {
            ReplayPlan::Text("ok".into())
        }
    });
    let s = setup(plan, false, false, 20, 5 * 60, 15 * 60).await;
    let lead_run = s
        .core
        .store
        .admit_run(Admission {
            thread_id: &s.lead_id,
            prompt: "Delegate a long productive task",
            actor: "user",
        })
        .unwrap();
    let binding = lead_binding(&s, &lead_run.id);
    let reply = s
        .core
        .crew_delegate_tool(
            &binding,
            &json!({ "bot": "builder", "prompt": "REPLAY-LONG productive work on the release patch" }),
        )
        .await
        .unwrap();
    let task_id = reply["task_id"].as_str().unwrap().to_owned();
    // The Chief's turn ends while the bot keeps working; the batch remains open until the bot settles.
    s.core
        .store
        .finish_run(&lead_run.id, RunState::Completed, None)
        .unwrap();
    s.core.crew_parent_run_ended(&s.lead_id, &lead_run.id);
    s.core.drain_project_queues(&s.project_id).await;

    let child = wait_until(2400, Duration::from_millis(10), || {
        worker_thread(&s, "builder")
    })
    .await
    .expect("builder executing");
    let at_twenty = wait_until(2400, Duration::from_millis(10), || {
        active_snapshot(&s.core, &child).filter(|snapshot| snapshot.0 == 20)
    })
    .await
    .expect("twenty productive steps observed");
    let (step_count_20, turns_20, budget_20, hit_20) = at_twenty;
    assert_eq!(step_count_20, 20);
    assert_eq!(turns_20, 1, "the first launch records one turn");
    assert_eq!(budget_20, 20);
    assert!(
        !hit_20,
        "twenty productive steps do not hit the twenty window"
    );
    assert_eq!(effective_turns(turns_20, step_count_20), 20);
    let first_run = s
        .core
        .store
        .thread(&child)
        .unwrap()
        .active_run
        .expect("builder run active")
        .id;
    let bot_at_twenty = s
        .core
        .crew_thread_bots(&s.lead_id)
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.bot_id == "builder")
        .unwrap();
    assert_eq!(bot_at_twenty.state, BotSessionState::Executing);
    let (ledger_all_20, ledger_billable_20) = ledger_rows(&s.core, &first_run);
    assert_eq!(ledger_all_20, 20);
    assert_eq!(
        ledger_billable_20, 20,
        "every productive step is a distinct billable request"
    );
    assert_eq!(s.emitted.load(Ordering::SeqCst), 20);
    println!(
        "TRACE_A at_step_20 step_count=20 turns_used=1 effective=20 hit=false billable=20 run={first_run}"
    );

    // Step 21: the effective window (turns_used + step_count - 1) goes past the budget and the
    // observer cancels the run; settlement pauses the bot.
    first_release.notify_one();
    let paused = wait_until(2400, Duration::from_millis(10), || {
        s.core
            .crew_thread_bots(&s.lead_id)
            .unwrap()
            .bots
            .into_iter()
            .find(|bot| bot.bot_id == "builder" && bot.state == BotSessionState::Paused)
    })
    .await
    .expect("builder paused at the turn budget");
    assert_eq!(paused.status_label, "Stopped · turn budget");
    let pause_error = paused.last_error.clone().unwrap_or_default();
    assert!(
        pause_error.contains("Turn budget (20) reached")
            && pause_error.contains("Builder's conversation")
            && pause_error.contains("Continue"),
        "{pause_error}"
    );
    assert!(
        !s.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .contains_key(&child),
        "the cancelled run is no longer active"
    );
    assert_eq!(
        s.emitted.load(Ordering::SeqCst),
        21,
        "the driver emitted 21 steps and the 21st triggered cancellation"
    );
    let first_run_state = s.core.store.run(&first_run).unwrap().state;
    assert_eq!(first_run_state, RunState::Cancelled);
    let (ledger_all_21, ledger_billable_21) = ledger_rows(&s.core, &first_run);
    assert_eq!(
        ledger_billable_21, 21,
        "the triggering request is also billed once"
    );
    assert_eq!(ledger_all_21, 21);
    assert_eq!(
        s.core.crew.channels.task_turns_used(&s.lead_id, &task_id),
        1
    );

    // An all-Stopped batch still wakes the Chief with the settled result.
    let results = bot_results(&s.core, &s.lead_id);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["status"], "Stopped");
    assert_eq!(results[0]["taskId"], task_id.as_str());
    assert_eq!(results[0]["workerThreadId"], child.as_str());
    assert!(
        results[0]["error"]
            .as_str()
            .is_some_and(|error| error.contains("Turn budget (20) reached")),
        "{results:?}"
    );
    wait_until(2400, Duration::from_millis(10), || {
        let wake_prompt = s.runs.lock().unwrap().iter().any(|(thread, _, prompt)| {
            thread == &s.lead_id
                && prompt.contains("<crew-bot-results")
                && prompt.contains(&task_id)
                && prompt.contains("status=Stopped")
        });
        (consecutive_wakes(&s.core, &s.lead_id) == 1
            && !has_pending_batches(&s.core, &s.lead_id)
            && s.core.store.list_queue(&s.lead_id).unwrap().is_empty()
            && wake_prompt)
            .then_some(())
    })
    .await
    .expect("all-Stopped batch enqueues one wake note");
    assert!(
        s.core.store.crew_goal(&s.lead_id).unwrap().is_none(),
        "a non-goal channel task records no goal proof or verification receipt"
    );
    let parent_messages = parent_texts(&s.core, &s.lead_id);
    assert!(
        parent_messages.iter().any(|text| {
            text.contains(&task_id)
                && text.contains("Stopped")
                && text.contains("Turn budget (20) reached")
        }),
        "the parent transcript carries the outcome assistant message: {parent_messages:?}"
    );
    println!(
        "TRACE_A hit_at_step_21 step_count=21 turns_used=1 effective=21 hit=true run_state=Cancelled bot_state=Paused status_label=Stopped · turn budget billable=21 wakes=1 pending_batches=false parent_assistant_message=true error={pause_error}"
    );

    // Read-only check of the other composer: a person's `continue` in the main/human composer
    // routes to the Chief (CoSDirect) before the deterministic continue branches
    // (channel_router/post.rs:66-90; ops/channel_api/control.rs:217-220), so it does not reset the
    // paused bot's window. The bot stays Paused and the task still has its one spent turn.
    let main_composer = s
        .core
        .crew_post_thread_channel(
            &s.lead_id,
            &ThreadPostRequest {
                project_id: s.project_id.clone(),
                text: "continue".into(),
                mode: Some(CrewThreadMode::Team),
                reply_to_task_id: None,
                run_solo_once: false,
                estimated_files: None,
                requires_new_test: false,
                target_bot_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(main_composer.target, ThreadRouteTarget::CoSDirect);
    assert_eq!(main_composer.llm_routing_calls, 0);
    let still_paused = s
        .core
        .crew_thread_bots(&s.lead_id)
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.bot_id == "builder")
        .unwrap();
    assert_eq!(still_paused.state, BotSessionState::Paused);
    assert_eq!(
        s.core.crew.channels.task_turns_used(&s.lead_id, &task_id),
        1,
        "the main composer does not reset the paused task's window"
    );
    assert!(s.core.store.list_queue(&s.lead_id).unwrap().is_empty());
    println!(
        "TRACE_A main_composer_continue target=CoSDirect bot_state=Paused task_turns_used=1 queue=0"
    );

    // The direct Continue action (what the bot's own composer sends) resumes the paused task with
    // a fresh window. A plain message in the main composer routes to the Chief instead.
    let continue_reply = s
        .core
        .crew_send_direct_bot_message(
            &s.lead_id,
            "builder",
            &DirectBotMessageRequest {
                project_id: s.project_id.clone(),
                client_message_id: "continue-builder-1".into(),
                text: "continue".into(),
                action: DirectBotAction::Continue,
                reply_to_task_id: None,
                attachment_ids: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(continue_reply.message.bot_id, "builder");
    assert!(matches!(
        continue_reply.message.action,
        DirectBotAction::Continue
    ));
    assert!(matches!(
        continue_reply.message.status,
        DirectBotMessageStatus::Queued
    ));
    assert_eq!(
        continue_reply.message.task_id.as_deref(),
        Some(task_id.as_str())
    );
    assert_eq!(
        continue_reply.message.queued_text.as_deref(),
        Some("continue")
    );
    assert_eq!(
        s.core.crew.channels.task_turns_used(&s.lead_id, &task_id),
        0,
        "continue resets the task's turn window to zero"
    );
    let resumed_state = s
        .core
        .crew_thread_bots(&s.lead_id)
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.bot_id == "builder")
        .unwrap()
        .state;
    assert!(
        matches!(
            resumed_state,
            BotSessionState::Queued | BotSessionState::Acquiring | BotSessionState::Executing
        ),
        "the direct Continue re-enqueued the task (state {resumed_state:?})"
    );
    println!("TRACE_A direct_continue action=Continue status=Queued task_turns_used=0");
    s.core.drain_project_queues(&s.project_id).await;

    let child_2 = wait_until(2400, Duration::from_millis(10), || {
        worker_thread(&s, "builder")
    })
    .await
    .expect("builder executing after continue");
    let at_twenty_2 = wait_until(2400, Duration::from_millis(10), || {
        active_snapshot(&s.core, &child_2).filter(|snapshot| snapshot.0 == 20)
    })
    .await
    .expect("twenty fresh steps observed after continue");
    let (step_count_2, turns_2, budget_2, hit_2) = at_twenty_2;
    assert_eq!(step_count_2, 20);
    assert_eq!(
        turns_2, 1,
        "the relaunch records one turn in the new window"
    );
    assert_eq!(budget_2, 20);
    assert!(
        !hit_2,
        "the new window allows another twenty productive steps"
    );
    assert_eq!(effective_turns(turns_2, step_count_2), 20);
    assert_eq!(
        s.core.crew.channels.task_turns_used(&s.lead_id, &task_id),
        1
    );
    let second_run = s
        .core
        .store
        .thread(&child_2)
        .unwrap()
        .active_run
        .expect("second run active")
        .id;
    second_release.notify_one();
    let done = wait_until(2400, Duration::from_millis(10), || {
        s.core
            .crew_thread_bots(&s.lead_id)
            .unwrap()
            .bots
            .into_iter()
            .find(|bot| bot.bot_id == "builder" && bot.state == BotSessionState::Dormant)
    })
    .await
    .expect("builder done after the fresh window");
    assert_eq!(done.status_label, "Done");
    assert_eq!(
        s.core.store.run(&second_run).unwrap().state,
        RunState::Completed
    );
    let (_, second_billable) = ledger_rows(&s.core, &second_run);
    assert_eq!(second_billable, 20);
    assert_eq!(
        s.core.crew.channels.task_turns_used(&s.lead_id, &task_id),
        1
    );
    println!(
        "TRACE_A second_window step_count=20 turns_used=1 effective=20 hit=false billable=20 run_state=Completed bot_state=Dormant status_label=Done task_turns_used=1"
    );
    s.core.runs.shutdown().await;
}
