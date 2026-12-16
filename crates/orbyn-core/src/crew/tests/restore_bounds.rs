//! F5 restore-once: block bound and cancellation when a plan reappears before the next run.

use orbyn_contracts::AgUiEvent;
use serde_json::json;

use super::restore::{
    append, append_compaction, append_plan, default_plan, fixture, lost_events, plan,
    restore_events, worker_view,
};

#[tokio::test]
async fn restore_block_is_bounded_and_a_reappearing_plan_cancels_the_pending_restore() {
    // A long plan is capped: at most 24 items, item line budget, whole block under 2200 chars.
    let f = fixture().await;
    let long: Vec<(String, &str)> = (0..40)
        .map(|index| (format!("Item {index} {}", "x".repeat(180)), "pending"))
        .collect();
    let long_refs: Vec<(&str, &str)> = long
        .iter()
        .map(|(title, status)| (title.as_str(), *status))
        .collect();
    append_plan(&f.w, &f.worker, plan(&long_refs));
    append_compaction(&f.w, &f.worker);
    append(
        &f.w,
        &f.worker,
        &AgUiEvent::ToolCallEnd {
            tool_call_id: "after".into(),
        },
    );
    let (answer, refused) = f.w.call(&f.token, "crew_restore_plan", json!({})).await;
    assert!(!refused, "{answer}");
    let promised = answer["item_count"].as_u64().expect("item count") as usize;
    assert!(
        promised > 0 && promised <= 24,
        "bounded item count: {promised}"
    );
    let thread = f.w.core.store.thread(&f.worker).unwrap();
    let context =
        f.w.core
            .crew_turn_context(&thread, "Continue the work.", &[])
            .expect("restored context");
    let start = context.find("<crew_restored_plan").expect("block start");
    let end =
        context.find("</crew_restored_plan>").expect("block end") + "</crew_restored_plan>".len();
    let block = &context[start..end];
    assert!(
        block.chars().count() <= 2_200,
        "block is bounded: {}",
        block.chars().count()
    );
    assert_eq!(
        block
            .matches(
                "
- "
            )
            .count(),
        promised
    );
    assert!(!block.contains("Item 39 "));
    let (recovery, _) = worker_view(&f.w, &f.worker).await;
    assert_eq!(
        recovery.expect("bounded recovery").item_count,
        Some(promised as u32)
    );

    // If the worker reports its plan again between request and next run, the old snapshot is
    // cancelled instead of overwriting the current plan; no restored block is injected.
    let f = fixture().await;
    lost_events(&f.w, &f.worker);
    let (_, refused) = f.w.call(&f.token, "crew_restore_plan", json!({})).await;
    assert!(!refused);
    append_plan(&f.w, &f.worker, default_plan());
    let thread = f.w.core.store.thread(&f.worker).unwrap();
    let context =
        f.w.core
            .crew_turn_context(&thread, "Continue the work.", &[])
            .unwrap_or_default();
    assert!(!context.contains("crew_restored_plan"), "{context}");
    let events = restore_events(&f.w, &f.worker);
    assert_eq!(
        events.last().map(|event| event["state"].clone()),
        Some(json!("cancelled"))
    );
    assert_eq!(events.last().unwrap()["reason"], "plan_reappeared");
    let (recovery, notices) = worker_view(&f.w, &f.worker).await;
    assert!(recovery.is_none());
    assert!(notices.iter().all(|notice| !matches!(
        notice.code.as_str(),
        "worker_plan_lost"
            | "worker_plan_restore_requested"
            | "worker_plan_restored"
            | "worker_plan_unavailable"
    )));
    let (_, refused) = f.w.call(&f.token, "crew_restore_plan", json!({})).await;
    assert!(refused, "a plan that reappeared needs no restore");
}
