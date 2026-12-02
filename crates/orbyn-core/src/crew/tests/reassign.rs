//! A card dropped on an engine chip (the board's reassign): a task whose worker never ran is cancelled and its lead is asked to
//! start it again on the engine named, only when that engine could take it, and nothing is written otherwise.

use super::could_not_start::refused_after_routing;
use super::harness::Turn;
use super::review_support::{arc, crew};
use crate::crew::retry_start::CHOSEN_ENGINE_REFUSED;
use crate::error::CoreError;

fn cancels(w: &super::harness::World) -> usize {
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
