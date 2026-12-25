//! Trace (a): productive long channel task runs continuously past 20 steps and completes.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use orbyn_contracts::{BotSessionState, RunState};
use serde_json::json;
use tokio::sync::Notify;

use super::super::wait_until;
use super::support::{
    ReplayPlan, active_snapshot, bot_results, consecutive_wakes, effective_turns,
    has_pending_batches, lead_binding, ledger_rows, parent_texts, setup, worker_thread,
};
use crate::store::Admission;

// Trace (a): productive long task runs continuously past 20 steps without pausing.
#[tokio::test]
async fn a_productive_long_task_runs_continuously_past_twenty_steps() {
    let first_release = Arc::new(Notify::new());
    let g1 = first_release.clone();
    let plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync> = Arc::new(move |prompt| {
        if prompt.contains("REPLAY-LONG") {
            ReplayPlan::UsageBoundary {
                before: 20,
                release: g1.clone(),
                after: 5,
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
    let (step_count_20, turns_20, budget_20) = at_twenty;
    assert_eq!(step_count_20, 20);
    assert_eq!(turns_20, 1);
    assert_eq!(budget_20, 20);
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
    assert_eq!(ledger_billable_20, 20);
    assert_eq!(s.emitted.load(Ordering::SeqCst), 20);

    // Steps 21..=25 continue uninterrupted and complete cleanly.
    first_release.notify_one();
    let done = wait_until(2400, Duration::from_millis(10), || {
        s.core
            .crew_thread_bots(&s.lead_id)
            .unwrap()
            .bots
            .into_iter()
            .find(|bot| bot.bot_id == "builder" && bot.state == BotSessionState::Dormant)
    })
    .await
    .expect("builder completes continuously past 20 steps");
    assert_eq!(done.status_label, "Done");
    assert_eq!(s.emitted.load(Ordering::SeqCst), 25);
    assert_eq!(
        s.core.store.run(&first_run).unwrap().state,
        RunState::Completed
    );
    let (ledger_all_25, ledger_billable_25) = ledger_rows(&s.core, &first_run);
    assert_eq!(ledger_all_25, 25);
    assert_eq!(ledger_billable_25, 25);

    let results = bot_results(&s.core, &s.lead_id);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["status"], "Done");
    assert_eq!(results[0]["taskId"], task_id.as_str());
    wait_until(2400, Duration::from_millis(10), || {
        (consecutive_wakes(&s.core, &s.lead_id) == 1
            && !has_pending_batches(&s.core, &s.lead_id)
            && s.core.store.list_queue(&s.lead_id).unwrap().is_empty())
        .then_some(())
    })
    .await
    .expect("completed continuous batch wakes the Chief once");
    let parent_messages = parent_texts(&s.core, &s.lead_id);
    assert!(
        parent_messages
            .iter()
            .any(|text| text.contains(&task_id) && text.contains("Done")),
        "{parent_messages:?}"
    );
    s.core.runs.shutdown().await;
}
