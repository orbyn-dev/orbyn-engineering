//! G11 structural marker: a service-attested `crew.delegated_work` event is recorded on the parent
//! thread when a Chief run ends with work remaining (or unknown), metadata/counts only; complete
//! and none runs write nothing, and no task title, job command or model text leaks into it.

use orbyn_contracts::{AgUiEvent, RunState};
use serde_json::Value;

use super::delegated_work::{base_world, complete_lane, pending_work};
use crate::crew::session_view::DELEGATED_WORK_EVENT;
use crate::crew::tests::support::harness::World;
use crate::store::Admission;

fn markers(w: &World) -> Vec<Value> {
    w.core
        .store
        .thread_event_tail(&w.lead, 500)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == DELEGATED_WORK_EVENT => Some(value),
            _ => None,
        })
        .collect()
}

async fn end_parent_run(w: &World) -> String {
    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &w.lead,
            prompt: "Summarize the current work.",
            actor: "test",
        })
        .unwrap();
    w.core
        .store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    w.core.crew_channel_run_ended(&w.lead, &run.id).await;
    run.id
}

#[tokio::test]
async fn run_end_with_work_remaining_writes_counts_only_marker() {
    let w = base_world().await;
    pending_work(&w);
    let run_id = end_parent_run(&w).await;
    let events = markers(&w);
    assert_eq!(events.len(), 1, "one marker for the Chief run end");
    let event = &events[0];
    assert_eq!(event["schema"], 1);
    assert_eq!(event["state"], "work_remaining");
    assert_eq!(event["reason"], Value::Null);
    assert_eq!(event["run_id"], run_id);
    assert_eq!(event["no_side_effects"], true);
    // The same exact counts as the live read model (no invented numbers).
    let live = w
        .core
        .crew_thread_session(&w.lead)
        .await
        .unwrap()
        .delegated_work
        .unwrap();
    for key in [
        "running_workers",
        "waiting_workers",
        "open_tasks",
        "awaiting_verification",
        "blocked_tasks",
        "ready_tasks",
        "running_jobs",
        "queued_direct_messages",
    ] {
        assert_eq!(
            event[key],
            serde_json::to_value(live.clone()).unwrap()[key],
            "{key}"
        );
    }
    assert_eq!(event["awaiting_verification"], 1);
    assert_eq!(event["blocked_tasks"], 3);
    assert_eq!(event["ready_tasks"], 4);
    // Metadata only: no task titles, evidence, model prompt/reply or job text.
    let wire = serde_json::to_string(event).unwrap();
    for secret in [
        "Shared controls",
        "Release checklist",
        "Verified HEAD",
        "Summarize the current work",
        "done",
    ] {
        assert!(!wire.contains(secret), "marker must not contain {secret:?}");
    }
}

#[tokio::test]
async fn run_end_complete_or_none_writes_no_marker() {
    let none = base_world().await;
    end_parent_run(&none).await;
    assert!(
        markers(&none).is_empty(),
        "no marker when no delegated work"
    );
    assert_eq!(
        none.core
            .crew_thread_session(&none.lead)
            .await
            .unwrap()
            .delegated_work
            .unwrap()
            .state,
        "none"
    );

    let complete = base_world().await;
    complete_lane(&complete);
    end_parent_run(&complete).await;
    assert!(
        markers(&complete).is_empty(),
        "no marker when all work is verified complete"
    );
    assert_eq!(
        complete
            .core
            .crew_thread_session(&complete.lead)
            .await
            .unwrap()
            .delegated_work
            .unwrap()
            .state,
        "complete"
    );
}

#[tokio::test]
async fn unknown_work_writes_unknown_marker_without_counts() {
    let w = base_world().await;
    pending_work(&w);
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    w.core.store.untrust_project_for_test(&project);
    w.core
        .record_delegated_work_marker(&w.lead, "run-untrusted")
        .await;
    let events = markers(&w);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["state"], "unknown");
    assert_eq!(events[0]["reason"], "untrusted_project");
    assert_eq!(events[0]["running_workers"], 0);
    assert_eq!(events[0]["awaiting_verification"], 0);
}
