//! The Crew listener persists its own event claims, separate from scheduled project tasks.

use orbyn_contracts::BackgroundRunState;
use serde_json::json;

use super::listeners::{NOW, claims, crew_with, hung, runs_of, task_of, threads, until_run};
use crate::crew::fixtures::audit_actions;
use crate::crew::tests::support::harness::world;

#[tokio::test]
async fn a_cancelled_schedule_survives_restart_without_replaying_missed_windows() {
    let w = world(true, hung()).await;
    let id = crew_with(
        &w,
        "Hourly",
        json!({ "kind": "schedule", "every_hours": 1 }),
        true,
    )
    .await;

    // A claim before sleep and a wake three hours later. Only the current window fires.
    let start = NOW.div_euclid(3600) * 3600;
    let wake = start + 3 * 3600;
    let previous = format!("schedule:{id}:{start}");
    assert!(w.core.store.claim_background_event(&previous).unwrap());
    w.core.crew_background_listeners_tick(wake).await.unwrap();
    let running = until_run(&w, &id, BackgroundRunState::Running).await;
    let expected = [previous, format!("schedule:{id}:{wake}")];
    assert_eq!(claims(&w), expected);
    let task = task_of(&w, &running);
    w.core
        .crew_cancel_task(&task, Some("Cancelled after wake."), "user")
        .await
        .unwrap();
    let settled = until_run(&w, &id, BackgroundRunState::NeedsReview).await;
    assert_eq!(
        settled.review_reason.as_deref(),
        Some("The run's task was cancelled.")
    );
    let count = threads(&w);

    // Check the persisted claims before ticking. A re-created claim or an engine refusal
    // after restart must not pass just because no new worker made it to Running.
    let w = w.restart().await;
    assert!(w.core.background_get(&id).unwrap().enabled);
    assert_eq!(claims(&w), expected);
    for now in [wake + 60, wake - 3600] {
        w.core.crew_background_listeners_tick(now).await.unwrap();
        assert_eq!(claims(&w), expected);
        assert!(audit_actions(&w.core, "crew.background.listener.refused").is_empty());
        let runs = runs_of(&w, &id);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].id, running.id);
        assert_eq!(runs[0].state, BackgroundRunState::NeedsReview);
        assert_eq!(runs[0].review_reason, settled.review_reason);
        assert_eq!(threads(&w), count);
    }
}
