//! K9-a Phase 2: Chief `crew_restore_context` and worker `crew_context_candidates` /
//! `crew_restore_context` tools, with actor audit, caps, cross-worker refusal, one-shot apply and
//! spoof refusal.

use orbyn_contracts::{
    AgUiEvent, ContextRestoreCandidates, SessionContextRestore, SessionRestoreCandidate,
};
use serde_json::{Value, json};

use super::{compaction, fixture, message};
use crate::crew::tests::restore::Fixture;
use crate::crew::tests::support::harness::World;
use crate::store::NewThread;

mod worker;

const EVENT: &str = "crew.context_restore";

pub(super) fn long(tag: &str) -> String {
    format!(
        "{tag} <data> & \"quote\" {} CANARY_{tag}_TAIL",
        "x".repeat(220)
    )
}

pub(super) fn item(candidate: &SessionRestoreCandidate) -> Value {
    json!({ "id": candidate.id, "source_digest": candidate.source_digest })
}

pub(super) fn restore_events(w: &World, worker: &str) -> Vec<Value> {
    w.core
        .store
        .events_after(worker, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == EVENT => Some(value),
            _ => None,
        })
        .collect()
}

pub(super) fn tool_events(w: &World, worker: &str) -> usize {
    w.core
        .store
        .events_after(worker, 0, 2_000)
        .unwrap()
        .into_iter()
        .filter(|row| {
            matches!(
                row.event,
                AgUiEvent::ToolCallStart { .. }
                    | AgUiEvent::ToolCallArgs { .. }
                    | AgUiEvent::ToolCallEnd { .. }
                    | AgUiEvent::ToolCallResult { .. }
            )
        })
        .count()
}

pub(super) async fn workers_restore(w: &World) -> Option<SessionContextRestore> {
    let view = w.core.crew_thread_session(&w.lead).await.ok()?;
    view.workers
        .into_iter()
        .find_map(|worker| worker.context_restore)
}

async fn chief_list(w: &World, fixture: &Fixture, episode: Option<&str>) -> (Value, bool) {
    let mut args = json!({ "action": "candidates", "worker_thread_id": fixture.worker });
    if let Some(episode) = episode {
        args["episode"] = json!(episode);
    }
    w.call(&w.lead_token, "crew_restore_context", args).await
}

#[tokio::test]
async fn chief_lists_and_selects_explicit_ids_with_chief_actor_and_one_shot_apply() {
    let f = fixture().await;
    let w = &f.w;
    message(w, &f.worker, "user", "u1", &long("chief-user"));
    message(w, &f.worker, "assistant", "a1", "short-body-zq");
    let episode = compaction(w, &f.worker, None);
    let (list_value, failed) = chief_list(w, &f, None).await;
    assert!(!failed, "{list_value}");
    let list: ContextRestoreCandidates = serde_json::from_value(list_value.clone()).unwrap();
    assert_eq!(list.episode, format!("compaction:{episode}"));
    assert_eq!(list.worker_thread_id, f.worker);
    assert_eq!(list.secret_omitted, 0);
    let list_text = list_value.to_string();
    assert!(
        !list_text.contains("CANARY_chief-user_TAIL"),
        "no full body in list"
    );
    let user = list
        .candidates
        .iter()
        .find(|c| c.kind == "user_text")
        .expect("user candidate");
    let prompts_before = w.sent_to(&f.worker).len();
    let tools_before = tool_events(w, &f.worker);
    let (selected_value, failed) = w
        .call(
            &w.lead_token,
            "crew_restore_context",
            json!({
                "action": "select",
                "worker_thread_id": f.worker,
                "episode": list.episode,
                "selection_id": "chief-sel-1",
                "items": [item(user)],
            }),
        )
        .await;
    assert!(!failed, "{selected_value}");
    let selected: SessionContextRestore = serde_json::from_value(selected_value).unwrap();
    assert_eq!(selected.state, "requested");
    assert_eq!(selected.selection_id, "chief-sel-1");
    assert_eq!(selected.actor, "chief");
    assert_eq!(selected.item_count, 1);
    assert_eq!(w.sent_to(&f.worker).len(), prompts_before, "no run starts");
    let events = restore_events(w, &f.worker);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["state"], "requested");
    assert_eq!(events[0]["actor"], "chief");
    assert!(!events[0].to_string().contains("CANARY_chief-user_TAIL"));
    assert!(!events[0].to_string().contains("short-body-zq"));
    let pending = workers_restore(w).await.expect("worker read model");
    assert_eq!(
        (pending.state.as_str(), pending.actor.as_str()),
        ("requested", "chief")
    );
    // A second different selection is refused while the first is pending; the same id is idempotent.
    let (other, failed) = w
        .call(
            &w.lead_token,
            "crew_restore_context",
            json!({
                "action": "select",
                "worker_thread_id": f.worker,
                "episode": list.episode,
                "selection_id": "chief-sel-2",
                "items": [item(user)],
            }),
        )
        .await;
    assert!(failed, "{other}");
    assert!(
        other["message"]
            .as_str()
            .unwrap()
            .contains("Another context restore selection is pending")
    );
    // A bare /compact does not consume the pending Chief selection.
    let thread = w.core.store.thread(&f.worker).unwrap();
    let compact = w
        .core
        .crew_turn_context(&thread, "/compact", &[])
        .unwrap_or_default();
    assert!(!compact.contains("crew_restored_context"));
    // The next non-bare run restores the escaped recorded text once.
    let first = w
        .core
        .crew_turn_context(&thread, "Continue.", &[])
        .expect("restored context");
    assert_eq!(first.matches("<crew_restored_context").count(), 1);
    assert!(
        first.contains("Recorded context selected by the Chief for this attempt, restored once.")
    );
    assert!(first.contains("CANARY_chief-user_TAIL"));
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
            .any(|event| event["state"] == "applied" && event["actor"] == "chief")
    );
    let applied = workers_restore(w).await.expect("applied read model");
    assert_eq!(
        (applied.state.as_str(), applied.actor.as_str()),
        ("applied", "chief")
    );
    assert!(applied.applied_at.is_some());
    assert!(!applied.items.is_empty());
    assert!(
        !serde_json::to_string(&events)
            .unwrap()
            .contains("short-body-zq")
    );
    assert!(
        !serde_json::to_string(&applied)
            .unwrap()
            .contains("short-body-zq")
    );
    assert_eq!(
        tool_events(w, &f.worker),
        tools_before,
        "no tool call is replayed"
    );
}

#[tokio::test]
async fn chief_cancel_is_idempotent_and_audited_as_chief() {
    let f = fixture().await;
    let w = &f.w;
    message(w, &f.worker, "user", "u1", "Cancel me once.");
    let episode = compaction(w, &f.worker, None);
    let (list_value, failed) = chief_list(w, &f, None).await;
    assert!(!failed, "{list_value}");
    let list: ContextRestoreCandidates = serde_json::from_value(list_value).unwrap();
    let user = list
        .candidates
        .iter()
        .find(|c| c.kind == "user_text")
        .unwrap();
    let select = json!({
        "action": "select",
        "worker_thread_id": f.worker,
        "episode": format!("compaction:{episode}"),
        "selection_id": "chief-cancel-1",
        "items": [item(user)],
    });
    let (selected, failed) = w.call(&w.lead_token, "crew_restore_context", select).await;
    assert!(!failed, "{selected}");
    let cancel = json!({
        "action": "cancel",
        "worker_thread_id": f.worker,
        "episode": format!("compaction:{episode}"),
        "selection_id": "chief-cancel-1",
    });
    let (cancelled, failed) = w
        .call(&w.lead_token, "crew_restore_context", cancel.clone())
        .await;
    assert!(!failed, "{cancelled}");
    let state: SessionContextRestore = serde_json::from_value(cancelled).unwrap();
    assert_eq!(
        (state.state.as_str(), state.actor.as_str()),
        ("cancelled", "chief")
    );
    // Cancelling the same selection again is idempotent.
    let (again, failed) = w.call(&w.lead_token, "crew_restore_context", cancel).await;
    assert!(!failed, "{again}");
    assert_eq!(again["state"], "cancelled");
    // An unknown selection is refused.
    let (unknown, failed) = w
        .call(
            &w.lead_token,
            "crew_restore_context",
            json!({
                "action": "cancel",
                "worker_thread_id": f.worker,
                "episode": format!("compaction:{episode}"),
                "selection_id": "no-such-selection",
            }),
        )
        .await;
    assert!(failed, "{unknown}");
}

#[tokio::test]
async fn chief_tool_refuses_untrusted_other_thread_other_worker_and_forged_fields() {
    let f = fixture().await;
    let w = &f.w;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    message(w, &f.worker, "user", "u1", "Chief refusal text.");
    let episode = compaction(w, &f.worker, None);
    let (list_value, failed) = chief_list(w, &f, None).await;
    assert!(!failed, "{list_value}");
    let list: ContextRestoreCandidates = serde_json::from_value(list_value).unwrap();
    let user = list
        .candidates
        .iter()
        .find(|c| c.kind == "user_text")
        .unwrap();
    // Forged actor/state/block fields are not tool arguments.
    for forged in [
        json!({ "action": "select", "worker_thread_id": f.worker, "episode": list.episode, "items": [item(user)], "actor": "person" }),
        json!({ "action": "select", "worker_thread_id": f.worker, "episode": list.episode, "items": [item(user)], "state": "applied" }),
        json!({ "action": "select", "worker_thread_id": f.worker, "episode": list.episode, "items": [item(user)], "block_digest": "sha256:deadbeef" }),
    ] {
        let (answer, failed) = w.call(&w.lead_token, "crew_restore_context", forged).await;
        assert!(failed, "forged fields must be refused: {answer}");
        assert!(
            answer["message"]
                .as_str()
                .unwrap()
                .contains("not an argument"),
            "{answer}"
        );
    }
    // Another thread's/worker's id is refused: the lead is not a worker of this conversation.
    let other = w
        .core
        .store
        .create_thread(NewThread {
            project_id: project.clone(),
            title: "other".into(),
            engine: "alpha".into(),
            model: None,
            cwd: w.core.store.thread(&w.lead).unwrap().cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    for foreign in [other, w.lead.clone()] {
        let (answer, failed) = w
            .call(
                &w.lead_token,
                "crew_restore_context",
                json!({ "action": "candidates", "worker_thread_id": foreign, "episode": format!("compaction:{episode}") }),
            )
            .await;
        assert!(failed, "foreign worker must be refused: {answer}");
        assert!(
            answer["message"]
                .as_str()
                .unwrap()
                .contains("worker thread"),
            "{answer}"
        );
    }
    // Unknown action is refused.
    let (answer, failed) = w
        .call(
            &w.lead_token,
            "crew_restore_context",
            json!({ "action": "restore_everything", "worker_thread_id": f.worker }),
        )
        .await;
    assert!(failed, "{answer}");
    // Untrusted project is refused.
    w.core.store.untrust_project_for_test(&project);
    let (answer, failed) = chief_list(w, &f, None).await;
    assert!(failed, "{answer}");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("Trust this project"),
        "{answer}"
    );
    w.core.store.trust_project(&project, "test").unwrap();
}

#[tokio::test]
async fn chief_tool_rejects_digest_mismatch_and_over_cap_selections() {
    let f = fixture().await;
    let w = &f.w;
    for index in 0..9 {
        message(
            w,
            &f.worker,
            "user",
            &format!("short-{index}"),
            &format!("Short message {index}."),
        );
    }
    for index in 0..4 {
        message(
            w,
            &f.worker,
            "assistant",
            &format!("long-{index}"),
            &format!("long-{index} {}", "L".repeat(3_500)),
        );
    }
    let episode = compaction(w, &f.worker, None);
    let (list_value, failed) = chief_list(w, &f, None).await;
    assert!(!failed, "{list_value}");
    let list: ContextRestoreCandidates = serde_json::from_value(list_value).unwrap();
    let shorts: Vec<&SessionRestoreCandidate> = list
        .candidates
        .iter()
        .filter(|c| c.kind == "user_text")
        .take(9)
        .collect();
    assert_eq!(shorts.len(), 9);
    let (over_items, failed) = w
        .call(
            &w.lead_token,
            "crew_restore_context",
            json!({
                "action": "select",
                "worker_thread_id": f.worker,
                "episode": format!("compaction:{episode}"),
                "selection_id": "chief-over-items",
                "items": shorts.iter().map(|c| item(c)).collect::<Vec<_>>(),
            }),
        )
        .await;
    assert!(failed, "{over_items}");
    assert!(
        over_items["message"]
            .as_str()
            .unwrap()
            .contains("Select 1 to 8"),
        "{over_items}"
    );
    // A wrong digest is refused, never substituted.
    let mut bad = item(shorts[0]);
    bad["source_digest"] = json!("0".repeat(64));
    let (answer, failed) = w
        .call(
            &w.lead_token,
            "crew_restore_context",
            json!({
                "action": "select",
                "worker_thread_id": f.worker,
                "episode": format!("compaction:{episode}"),
                "selection_id": "chief-bad-digest",
                "items": [bad],
            }),
        )
        .await;
    assert!(failed, "{answer}");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("no longer available"),
        "{answer}"
    );
    // Four long items are over the 12 KiB block cap and are rejected, never trimmed.
    let longs: Vec<&SessionRestoreCandidate> = list
        .candidates
        .iter()
        .filter(|c| c.kind == "assistant_text" && c.bytes > 3_000)
        .take(4)
        .collect();
    assert_eq!(longs.len(), 4);
    let (answer, failed) = w
        .call(
            &w.lead_token,
            "crew_restore_context",
            json!({
                "action": "select",
                "worker_thread_id": f.worker,
                "episode": format!("compaction:{episode}"),
                "selection_id": "chief-over-cap",
                "items": longs.iter().map(|c| item(c)).collect::<Vec<_>>(),
            }),
        )
        .await;
    assert!(failed, "{answer}");
    assert!(
        answer["message"].as_str().unwrap().contains("12 KiB"),
        "{answer}"
    );
    assert!(
        restore_events(w, &f.worker).is_empty(),
        "refused selections write no audit event"
    );
}
