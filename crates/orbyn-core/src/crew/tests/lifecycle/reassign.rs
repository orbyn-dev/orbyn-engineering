//! A card dropped on an engine chip or menu "Reassign engine" (the board's reassign): either a task whose worker never ran OR
//! any active non-final task is cancelled preserving all history and its lead is asked to start it again on the engine named,
//! only when that engine could take it and is not the current engine; final tasks and background leads are refused.

use orbyn_contracts::{FlowColumnId as Column, ResultState};
use serde_json::json;

use crate::crew::retry_start::CHOSEN_ENGINE_REFUSED;
use crate::crew::tests::flow::support::page;
use crate::crew::tests::lifecycle::could_not_start::refused_after_routing;
use crate::crew::tests::review::support::{arc, built, crew};
use crate::crew::tests::support::harness::{Turn, brief, key};
use crate::error::CoreError;

fn cancels(w: &crate::crew::tests::support::harness::World) -> usize {
    w.core
        .store
        .list_audit(None, 500)
        .unwrap()
        .iter()
        .filter(|row| row.action.starts_with("crew.task.cancel"))
        .count()
}

#[tokio::test]
async fn an_engine_that_cannot_take_the_task_changes_nothing() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let id = refused_after_routing(&w, "Dropped on the wrong chip.").await;
    let refusing = "alpha";
    for engine in ["no-such-engine", refusing] {
        let answer = w.core.crew_reassign(&id, engine, "user").await;
        assert!(
            matches!(&answer, Err(CoreError::CrewTaskBusy(why)) if why == CHOSEN_ENGINE_REFUSED),
            "{engine}: {answer:?}"
        );
    }
    assert_eq!(w.task(&id).state, "needs_person", "the task is as it was");
    assert_eq!(cancels(&w), 0, "nothing was written");
}

#[tokio::test]
async fn a_card_dropped_on_another_engine_is_cancelled_and_the_lead_names_that_engine() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let id = refused_after_routing(&w, "Dropped on beta.").await;
    let done = w.core.crew_reassign(&id, "beta", "user").await.unwrap();
    assert_eq!((done.task.as_str(), done.lead_told), (id.as_str(), true));
    assert_eq!(w.task(&id).state, "cancelled");
    w.until("the lead is asked", |w| {
        w.sent_to(&w.lead)
            .iter()
            .any(|t| t.contains("could not start"))
    })
    .await;
    let note = w
        .sent_to(&w.lead)
        .into_iter()
        .find(|t| t.contains("could not start"))
        .unwrap();
    assert!(note.contains(&id) && note.contains("crew_start") && note.contains("engine beta"));
}

#[tokio::test]
async fn a_running_task_is_reassigned_preserving_history_and_telling_the_lead() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    assert_eq!(w.task(&id).state, "running");

    let crew_id = w.task(&id).crew_id;
    let board = w
        .core
        .crew_flow_board(&crew_id, None, None, None, Some("running"), None, page())
        .unwrap();
    let card = board
        .columns
        .iter()
        .find(|c| c.column == Column::Running)
        .unwrap()
        .cards
        .iter()
        .find(|c| c.id == id)
        .unwrap();
    assert!(card.can_reassign);

    // Same engine and unknown engine are refused without cancelling.
    for engine in ["alpha", "no-such-engine"] {
        let answer = w.core.crew_reassign(&id, engine, "user").await;
        assert!(
            matches!(&answer, Err(CoreError::CrewTaskBusy(_))),
            "{engine}: {answer:?}"
        );
    }
    assert_eq!(w.task(&id).state, "running");
    assert_eq!(cancels(&w), 0);

    // Retry-elsewhere remains strictly limited to could_not_start.
    let retry = w.core.crew_retry_elsewhere(&id, "user").await;
    assert!(
        matches!(retry, Err(CoreError::CrewTaskBusy(_))),
        "{retry:?}"
    );
    assert_eq!(w.task(&id).state, "running");

    // Reassign to beta cancels the running task, preserves history, and asks the lead.
    let done = w.core.crew_reassign(&id, "beta", "user").await.unwrap();
    assert_eq!((done.task.as_str(), done.lead_told), (id.as_str(), true));
    assert_eq!(w.task(&id).state, "cancelled");

    // Task, run, brief object, result, and worker thread rows remain preserved.
    assert!(w.core.store.crew_task(&id).unwrap().is_some());
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    let worker_thread = run.worker_thread_id.expect("worker thread preserved");
    assert!(w.core.store.thread(&worker_thread).is_ok());
    assert!(w.core.store.crew_brief(&id).unwrap().is_some());
    let results = w.core.store.crew_results(&id).unwrap();
    assert!(results.iter().any(|r| r.state == ResultState::Cancelled));
    let audits = w.core.store.list_audit(None, 500).unwrap();
    assert!(audits.iter().any(|row| {
        row.action == "crew.task.cancel"
            && row
                .detail
                .get("reason")
                .and_then(|v| v.as_str())
                .is_some_and(|d| d.contains("Reassigned to another engine by the person."))
    }));

    w.until("the lead is asked", |w| {
        w.sent_to(&w.lead)
            .iter()
            .any(|t| t.contains("was reassigned by the person"))
    })
    .await;
    let note = w
        .sent_to(&w.lead)
        .into_iter()
        .find(|t| t.contains("was reassigned by the person"))
        .unwrap();
    assert!(
        note.contains(&id)
            && note.contains("crew_start")
            && note.contains("engine beta")
            && !note.contains("could not start"),
        "{note}"
    );

    // Final (cancelled) task cannot be reassigned again and has can_reassign = false.
    let board_after = w
        .core
        .crew_flow_board(
            &crew_id,
            None,
            None,
            None,
            Some("stopped_cancelled"),
            None,
            page(),
        )
        .unwrap();
    let after_card = board_after
        .columns
        .iter()
        .find(|c| c.column == Column::StoppedCancelled)
        .unwrap()
        .cards
        .iter()
        .find(|c| c.id == id)
        .unwrap();
    assert!(!after_card.can_reassign);
    let second = w.core.crew_reassign(&id, "beta", "user").await;
    assert!(
        matches!(second, Err(CoreError::CrewTaskBusy(_))),
        "{second:?}"
    );
}

#[tokio::test]
async fn a_passed_task_cannot_be_reassigned_and_has_can_reassign_false() {
    let w = crew(arc(|_, root| built(root))).await;
    let id = w.built_work().await;
    let crew_id = w.task(&id).crew_id;
    let board = w
        .core
        .crew_flow_board(&crew_id, None, None, None, Some("passed"), None, page())
        .unwrap();
    let card = board
        .columns
        .iter()
        .find(|c| c.column == Column::Passed)
        .unwrap()
        .cards
        .iter()
        .find(|c| c.id == id)
        .unwrap();
    assert!(!card.can_reassign);
    let answer = w.core.crew_reassign(&id, "beta", "user").await;
    assert!(
        matches!(answer, Err(CoreError::CrewTaskBusy(_))),
        "{answer:?}"
    );
    assert_eq!(w.task(&id).state, "passed");
    assert_eq!(cancels(&w), 0);
}
