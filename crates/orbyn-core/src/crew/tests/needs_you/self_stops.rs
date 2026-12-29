//! A stop the service made itself (the budget ran out, or the same check kept failing) is a trip-wire item on the needs-you
//! list with its own sentence, though no trip wire event records it; a stop the lead asked for, and an old stop, are not.

use orbyn_contracts::NeedsYouKind;

use crate::crew::tests::needs_you::core::{item_of, items, started_hanging, stop_task};
use crate::crew::tests::review::support::{arc, crew};
use crate::crew::tests::support::harness::Turn;

fn age(w: &crate::crew::tests::support::harness::World, id: &str, days: i64) {
    let at = crate::util::format_unix(crate::util::unix_now() - days * 86_400);
    w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET updated_at = ?1 WHERE id = ?2",
            rusqlite::params![at, id],
        )
        .unwrap();
}

#[tokio::test]
async fn a_budget_stop_is_listed_with_its_sentence_and_can_be_dismissed() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let id = started_hanging(&w, "Out of budget.").await;
    stop_task(&w, &id, "budget");
    let item = item_of(&w, NeedsYouKind::TripwireStop, &id);
    assert!(item.dismissible);
    assert_eq!(
        item.reason.as_deref(),
        Some("The task used up its budget, so the worker stopped.")
    );
    assert!(
        w.core
            .crew_needs_you_dismiss(NeedsYouKind::TripwireStop, &id, "user")
            .unwrap()
            .dismissed
    );
    assert!(items(&w).iter().all(|item| item.id != id));
}

#[tokio::test]
async fn a_repeated_failure_stop_is_listed_with_its_sentence() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let id = started_hanging(&w, "Failing.").await;
    stop_task(&w, &id, "repeated_failure");
    let item = item_of(&w, NeedsYouKind::TripwireStop, &id);
    assert_eq!(
        item.reason.as_deref(),
        Some("The same check kept failing, so the worker stopped.")
    );
}

#[tokio::test]
async fn a_stop_the_lead_asked_for_is_not_listed() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let asked = started_hanging(&w, "Asked to stop.").await;
    stop_task(&w, &asked, "lead_stopped");
    assert!(items(&w).iter().all(|item| item.id != asked));
}

#[tokio::test]
async fn an_old_stop_is_not_a_new_wait() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let old = started_hanging(&w, "Stopped long ago.").await;
    stop_task(&w, &old, "budget");
    age(&w, &old, 8);
    assert!(
        items(&w).iter().all(|item| item.id != old),
        "a stop older than a week is not a new wait"
    );
    age(&w, &old, 6);
    item_of(&w, NeedsYouKind::TripwireStop, &old);
}
