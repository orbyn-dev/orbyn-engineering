//! Worker MCP tool tests for K9-a Phase 2: own-thread candidates/select, cross-worker and forged
//! field refusal, worker actor, one-shot apply and F5 plan routing.

use orbyn_contracts::{AgUiEvent, ContextRestoreCandidates, SessionContextRestore};
use serde_json::json;

use super::super::{append, compaction, fixture, message, plan};
use super::{item, long, restore_events, tool_events, workers_restore};

#[tokio::test]
async fn worker_tools_list_and_select_only_the_workers_own_recorded_items() {
    let f = fixture().await;
    let w = &f.w;
    message(w, &f.worker, "user", "u1", &long("worker-user"));
    message(w, &f.worker, "assistant", "a1", "worker-short-body");
    let episode = compaction(w, &f.worker, None);
    let (list_value, failed) = w.call(&f.token, "crew_context_candidates", json!({})).await;
    assert!(!failed, "{list_value}");
    let list: ContextRestoreCandidates = serde_json::from_value(list_value.clone()).unwrap();
    assert_eq!(list.episode, format!("compaction:{episode}"));
    assert!(!list_value.to_string().contains("CANARY_worker-user_TAIL"));
    let user = list
        .candidates
        .iter()
        .find(|c| c.kind == "user_text")
        .unwrap();
    // A worker cannot name another thread/worker or pass forged audit fields.
    let (answer, failed) = w
        .call(
            &f.token,
            "crew_context_candidates",
            json!({ "worker_thread_id": f.worker }),
        )
        .await;
    assert!(failed, "{answer}");
    let (answer, failed) = w
        .call(
            &f.token,
            "crew_restore_context",
            json!({ "worker_thread_id": f.worker, "items": [item(user)] }),
        )
        .await;
    assert!(failed, "{answer}");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("worker_thread_id"),
        "{answer}"
    );
    for forged in [
        json!({ "items": [item(user)], "actor": "person" }),
        json!({ "items": [item(user)], "state": "applied" }),
        json!({ "items": [item(user)], "block_digest": "sha256:deadbeef" }),
    ] {
        let (answer, failed) = w.call(&f.token, "crew_restore_context", forged).await;
        assert!(failed, "{answer}");
        assert!(
            answer["message"]
                .as_str()
                .unwrap()
                .contains("not an argument"),
            "{answer}"
        );
    }
    // The Chief's list tool is not for workers; the worker's list is not for the lead.
    let (answer, failed) = w.call(&f.token, "crew_restore_context", json!({})).await;
    assert!(failed, "{answer}");
    let (answer, failed) = w
        .call(&w.lead_token, "crew_context_candidates", json!({}))
        .await;
    assert!(failed, "{answer}");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("Only the current Crew worker"),
        "{answer}"
    );
    // The worker selects its own recorded item; actor is worker and nothing starts.
    let prompts_before = w.sent_to(&f.worker).len();
    let tools_before = tool_events(w, &f.worker);
    let (selected_value, failed) = w
        .call(
            &f.token,
            "crew_restore_context",
            json!({ "episode": list.episode, "selection_id": "worker-sel-1", "items": [item(user)] }),
        )
        .await;
    assert!(!failed, "{selected_value}");
    let selected: SessionContextRestore = serde_json::from_value(selected_value).unwrap();
    assert_eq!(
        (selected.state.as_str(), selected.actor.as_str()),
        ("requested", "worker")
    );
    assert_eq!(w.sent_to(&f.worker).len(), prompts_before, "no run starts");
    let events = restore_events(w, &f.worker);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["actor"], "worker");
    let pending = workers_restore(w).await.expect("worker read model");
    assert_eq!(
        (pending.state.as_str(), pending.actor.as_str()),
        ("requested", "worker")
    );
    // A second different selection is refused; a bare /compact does not consume the pending one.
    let (other, failed) = w
        .call(
            &f.token,
            "crew_restore_context",
            json!({ "episode": list.episode, "selection_id": "worker-sel-2", "items": [item(user)] }),
        )
        .await;
    assert!(failed, "{other}");
    let thread = w.core.store.thread(&f.worker).unwrap();
    let compact = w
        .core
        .crew_turn_context(&thread, "/compact", &[])
        .unwrap_or_default();
    assert!(!compact.contains("crew_restored_context"));
    // The next non-bare run applies the worker-selected item once; actor worker is kept.
    let first = w
        .core
        .crew_turn_context(&thread, "Continue.", &[])
        .expect("restored context");
    assert_eq!(first.matches("<crew_restored_context").count(), 1);
    assert!(
        first.contains("Recorded context selected by the worker for this attempt, restored once.")
    );
    assert!(first.contains("CANARY_worker-user_TAIL"));
    assert!(first.contains("&lt;data&gt; &amp; &quot;quote&quot;"));
    let second = w
        .core
        .crew_turn_context(&thread, "Continue again.", &[])
        .unwrap_or_default();
    assert!(!second.contains("crew_restored_context"));
    let events = restore_events(w, &f.worker);
    assert!(
        events
            .iter()
            .any(|event| event["state"] == "applied" && event["actor"] == "worker")
    );
    let applied = workers_restore(w).await.expect("applied read model");
    assert_eq!(
        (applied.state.as_str(), applied.actor.as_str()),
        ("applied", "worker")
    );
    assert!(
        !serde_json::to_string(&events)
            .unwrap()
            .contains("worker-short-body")
    );
    assert!(
        !serde_json::to_string(&applied)
            .unwrap()
            .contains("worker-short-body")
    );
    assert_eq!(
        tool_events(w, &f.worker),
        tools_before,
        "no tool call is replayed"
    );
}

#[tokio::test]
async fn worker_tool_plan_selection_routes_through_f5_once() {
    let f = fixture().await;
    let w = &f.w;
    append(
        w,
        &f.worker,
        &AgUiEvent::ActivitySnapshot {
            message_id: "plan".into(),
            activity_type: "plan".into(),
            content: plan(),
            replace: None,
        },
    );
    message(w, &f.worker, "user", "u1", "Worker plan context text.");
    compaction(w, &f.worker, None);
    let (list_value, failed) = w.call(&f.token, "crew_context_candidates", json!({})).await;
    assert!(!failed, "{list_value}");
    let list: ContextRestoreCandidates = serde_json::from_value(list_value).unwrap();
    let plan_candidate = list
        .candidates
        .iter()
        .find(|c| c.kind == "plan_snapshot")
        .expect("plan candidate");
    let (selected, failed) = w
        .call(
            &f.token,
            "crew_restore_context",
            json!({ "episode": list.episode, "items": [item(plan_candidate)] }),
        )
        .await;
    assert!(!failed, "{selected}");
    let thread = w.core.store.thread(&f.worker).unwrap();
    let first = w
        .core
        .crew_turn_context(&thread, "Continue.", &[])
        .expect("plan restored context");
    assert_eq!(first.matches("<crew_restored_plan").count(), 1);
    assert!(!first.contains("<crew_restored_context"));
    assert!(first.contains("Fix the boundary case"));
    let second = w
        .core
        .crew_turn_context(&thread, "Continue again.", &[])
        .unwrap_or_default();
    assert!(!second.contains("crew_restored_plan"));
    let events = restore_events(w, &f.worker);
    assert!(
        events
            .iter()
            .any(|event| event["state"] == "applied" && event["actor"] == "worker")
    );
    let (list_after, failed) = w.call(&f.token, "crew_context_candidates", json!({})).await;
    assert!(!failed, "{list_after}");
    let list_after: ContextRestoreCandidates = serde_json::from_value(list_after).unwrap();
    let plan_after = list_after
        .candidates
        .iter()
        .find(|c| c.kind == "plan_snapshot")
        .unwrap();
    assert!(!plan_after.selectable);
    assert_eq!(plan_after.reason.as_deref(), Some("already_restored"));
}
