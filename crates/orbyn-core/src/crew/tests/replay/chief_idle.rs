//! Replay: the Chief goes idle.
//!
//! The parent turn finishes, then U2 produces at least 1,140 events with no turn end; the client
//! switches threads and reconnects. Baseline: the parent thread keeps its completed run while the
//! worker thread keeps its own history (thread-scoped event reads), and a restart ends the dead
//! process's run without marking delegated work complete. Gaps recorded in evidence: the web keeps
//! draft/scroll/client-side job subscriptions; `DelegatedBotSummary` has no last-known timestamp
//! field, so the last-known time is a frontend concern. Job/log scoping per selected thread is
//! proven here only for thread event reads, not for a jobs surface.

use orbyn_contracts::{AgUiEvent, BotSessionState, RunState};
use serde_json::json;

use super::{arc, lighthouse};
use crate::crew::tests::support::harness::{Turn, brief, key};
use crate::store::Admission;

const WORKER_EVENTS: usize = 1_140;

#[tokio::test]
async fn the_chief_turn_ends_while_u2_keeps_working_and_history_survives_reconnect() {
    // Only U2's worker turn runs the script; the parent turn is the recorded transcript below.
    let w = lighthouse(arc(|_, _| Turn::Hang)).await;

    // 1. The parent turn finishes normally with one assistant reply.
    let parent_run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &w.lead,
            prompt: "Summarise the release readiness review.",
            actor: "user",
        })
        .unwrap();
    w.core.store.mark_starting(&parent_run.id).unwrap();
    w.core.store.mark_running(&parent_run.id).unwrap();
    for event in [
        AgUiEvent::TextMessageStart {
            message_id: "chief-reply".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "chief-reply".into(),
            delta: "The release review is in progress with U2.".into(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: "chief-reply".into(),
        },
    ] {
        w.core
            .store
            .append_run_event(&parent_run.id, &event)
            .unwrap();
    }
    w.core
        .store
        .finish_run(&parent_run.id, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        w.core.store.run(&parent_run.id).unwrap().state,
        RunState::Completed
    );
    let parent_after = w.core.store.thread(&w.lead).unwrap();
    assert_eq!(parent_after.last_run_state, Some(RunState::Completed));
    assert!(parent_after.active_run.is_none());

    // 2. U2 keeps working after the Chief stopped streaming: 1,140 events with no turn end.
    let (answer, error) = w
        .start(
            brief(json!({ "outcome": "Own the shared controls." })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let task = answer["task"].as_str().unwrap().to_owned();
    let worker = w.worker(&task);
    w.until("U2 is working", |w| {
        w.core.store.thread(&worker).unwrap().active_run.is_some()
    })
    .await;
    let worker_run = w.core.store.thread(&worker).unwrap().active_run.unwrap().id;
    for n in 0..WORKER_EVENTS {
        w.core
            .store
            .append_run_event(
                &worker_run,
                &AgUiEvent::Custom {
                    name: "replay.progress".into(),
                    value: json!({ "n": n, "worker": "U2" }),
                },
            )
            .unwrap();
    }
    let progress = |rows: &[orbyn_contracts::ThreadEvent]| {
        rows.iter()
            .filter(|row| {
                matches!(&row.event, AgUiEvent::Custom { name, .. } if name == "replay.progress")
            })
            .count()
    };
    let worker_history = w.core.store.events_after(&worker, 0, 5000).unwrap();
    assert_eq!(progress(&worker_history), WORKER_EVENTS);
    // The finished Chief thread carries none of U2's events.
    let parent_history = w.core.store.events_after(&w.lead, 0, 5000).unwrap();
    assert_eq!(progress(&parent_history), 0);
    // Still live before the user switches away: the finished reply did not settle the job.
    assert!(w.core.store.thread(&worker).unwrap().active_run.is_some());
    assert_eq!(w.task(&task).state, "running");

    // 3. Switch threads and reconnect: a real restart over the same data folder.
    let w = w.restart().await;
    let parent = w.core.store.thread(&w.lead).unwrap();
    // The Chief's finished run and reply are still the completed record on the parent thread.
    assert_eq!(
        w.core.store.run(&parent_run.id).unwrap().state,
        RunState::Completed
    );
    let parent_reply = w.core.store.events_after(&w.lead, 0, 500).unwrap();
    assert!(
        parent_reply.iter().any(|row| matches!(
            &row.event,
            AgUiEvent::TextMessageContent { delta, .. }
                if delta.contains("The release review is in progress with U2.")
        )),
        "the finished Chief reply survives the reconnect"
    );
    // Any later run on the thread (a recovery wake) is not live; a last-known state is readable.
    assert!(parent.active_run.is_none());
    assert!(parent.last_run_state.is_some());
    // U2's history is intact, in order, to the last known event.
    let worker_history_after = w.core.store.events_after(&worker, 0, 5000).unwrap();
    assert!(
        worker_history_after.len() >= worker_history.len(),
        "no earlier worker history is lost on reconnect"
    );
    assert_eq!(
        progress(&worker_history_after),
        WORKER_EVENTS,
        "every reported event is still present after reconnect"
    );
    let last = worker_history_after
        .iter()
        .rev()
        .find_map(|row| match &row.event {
            AgUiEvent::Custom { name, value } if name == "replay.progress" => value["n"].as_u64(),
            _ => None,
        });
    assert_eq!(last, Some((WORKER_EVENTS - 1) as u64));
    // Reconcile on return before offering a retry: the dead run is not live and the task is not
    // reported as completed just because the Chief's turn finished.
    let thread = w.core.store.thread(&worker).unwrap();
    assert!(
        thread.active_run.is_none(),
        "the dead process's run is not live after reconnect"
    );
    assert!(
        thread.last_run_state.is_some(),
        "a last-known run state remains readable while disconnected"
    );
    // The restart reconciles the in-flight task to a concrete recovery state (the baseline's
    // shutdown cancels it); in no case does the Chief's finished reply make it completed.
    let recovered = w.task(&task).state;
    assert_ne!(recovered, "passed", "delegated work is not marked verified");
    assert_ne!(recovered, "completed");
    // The thread-scoped snapshot shows no live bot after reconnect, and it does not attach the
    // worker to the parent transcript by guessing from text: U2's history is read by its thread ID.
    let snapshot = w.core.crew_thread_bots(&w.lead).unwrap();
    assert!(
        snapshot
            .bots
            .iter()
            .all(|bot| bot.state != BotSessionState::Executing),
        "no worker is live after reconnect"
    );
    assert!(snapshot.goal.is_none(), "the replay has no goal");
}
