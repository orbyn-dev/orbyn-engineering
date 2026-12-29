//! K9-a backend: candidate extraction, selection/cancel limits and one-shot application.

mod apply;
mod facts;
mod tools;

pub(super) use facts::{record_approval, record_evidence};

use std::path::Path;

use orbyn_contracts::{
    AgUiEvent, CancelContextRestoreRequest, DecisionSourceKind, RecordDecisionRequest,
    SelectContextRestoreItem, SelectContextRestoreRequest,
};
use serde_json::{Value, json};

pub(super) use super::restore::fixture;
use crate::crew::tests::support::harness::World;
use crate::error::CoreError;

pub(super) fn append(w: &World, worker: &str, event: &AgUiEvent) {
    w.core.store.append_thread_event(worker, event).unwrap();
}

pub(super) fn message(w: &World, worker: &str, role: &str, id: &str, text: &str) {
    append(
        w,
        worker,
        &AgUiEvent::TextMessageStart {
            message_id: id.into(),
            role: role.into(),
        },
    );
    append(
        w,
        worker,
        &AgUiEvent::TextMessageContent {
            message_id: id.into(),
            delta: text.into(),
        },
    );
}

pub(super) fn compaction(w: &World, worker: &str, summary: Option<&str>) -> i64 {
    let mut value = json!({ "trigger": "auto" });
    if let Some(summary) = summary {
        value["summary"] = json!(summary);
    }
    append(
        w,
        worker,
        &AgUiEvent::Custom {
            name: "context.compacted".into(),
            value,
        },
    );
    w.core
        .store
        .thread_event_tail(worker, 50)
        .unwrap()
        .last()
        .map(|row| row.seq)
        .unwrap()
}

pub(super) fn plan() -> Value {
    json!({
        "steps": [
            { "title": "Fix the boundary case", "status": "in_progress" },
            { "title": "Update the examples", "status": "pending" }
        ]
    })
}

pub(super) fn record_decision(w: &World) -> String {
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    let _ = w.core.store.trust_project(&project, "test");
    let decision = w
        .core
        .crew_record_decision(
            &project,
            RecordDecisionRequest {
                domain: "settings".into(),
                setting_key: Some("notifications".into()),
                title: "Notification default policy".into(),
                rule_summary: "Preserve the explicit notification choice.".into(),
                choice_kind: "preserve".into(),
                rationale: Some("Keep user intent.".into()),
                assumptions: None,
                invalidation_conditions: None,
                source_kind: Some(DecisionSourceKind::PersonDirect),
                source_ref_id: None,
                origin_revision: Some("rev-1".into()),
                scopes: None,
            },
        )
        .unwrap();
    decision.id
}

pub(super) fn candidates(w: &World, worker: &str) -> orbyn_contracts::ContextRestoreCandidates {
    w.core
        .crew_context_restore_candidates(&w.lead, worker, None)
        .unwrap()
}

pub(super) fn instruction_file(w: &World, worker: &str, text: &str) -> String {
    let cwd = w.core.store.thread(worker).unwrap().cwd;
    let path = Path::new(&cwd).join("AGENTS.md");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
}

pub(super) fn select_request(
    worker: &str,
    episode: &str,
    selection_id: &str,
    items: &[&orbyn_contracts::SessionRestoreCandidate],
) -> SelectContextRestoreRequest {
    SelectContextRestoreRequest {
        worker_thread_id: worker.into(),
        episode: episode.into(),
        selection_id: selection_id.into(),
        items: items
            .iter()
            .map(|candidate| SelectContextRestoreItem {
                id: candidate.id.clone(),
                source_digest: candidate.source_digest.clone(),
            })
            .collect(),
    }
}

#[tokio::test]
async fn candidates_offer_recorded_sources_metadata_only_with_secret_and_too_large() {
    let f = fixture().await;
    let w = &f.w;
    let worker = f.worker.as_str();
    instruction_file(w, worker, "Current AGENTS instruction body.");
    record_decision(w);
    let long_user = format!(
        "Please restore this long recorded user message {} FULL_CANARY",
        "x".repeat(180)
    );
    message(w, worker, "user", "u1", &long_user);
    message(w, worker, "assistant", "a1", "Recorded assistant reply.");
    append(
        w,
        worker,
        &AgUiEvent::ToolCallResult {
            message_id: "t1".into(),
            tool_call_id: "call-1".into(),
            content: format!("Recorded tool output {} TOOL_CANARY", "y".repeat(5_000)),
            role: Some("tool".into()),
        },
    );
    append(
        w,
        worker,
        &AgUiEvent::ToolCallResult {
            message_id: "t2".into(),
            tool_call_id: "call-2".into(),
            content: "Short recorded tool output.".into(),
            role: Some("tool".into()),
        },
    );
    append(
        w,
        worker,
        &AgUiEvent::ActivitySnapshot {
            message_id: "plan".into(),
            activity_type: "plan".into(),
            content: plan(),
            replace: None,
        },
    );
    message(
        w,
        worker,
        "user",
        "secret",
        "my token ghp_qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
    );
    let episode = compaction(w, worker, Some("Provider recorded compaction summary."));

    let list = candidates(w, worker);
    assert_eq!(list.worker_thread_id, worker);
    assert_eq!(list.episode, format!("compaction:{episode}"));
    assert!(!list.truncated);
    assert_eq!(
        list.secret_omitted, 1,
        "the secret-bearing message is omitted"
    );
    let kinds: Vec<&str> = list.candidates.iter().map(|c| c.kind.as_str()).collect();
    for kind in [
        "user_text",
        "assistant_text",
        "tool_result",
        "decision",
        "compaction_summary",
        "plan_snapshot",
        "instruction",
    ] {
        assert!(kinds.contains(&kind), "missing {kind}: {kinds:?}");
    }
    let user = list
        .candidates
        .iter()
        .find(|c| c.kind == "user_text")
        .unwrap();
    assert_eq!(user.source, "thread_message");
    assert!(user.reference.starts_with("message:"));
    assert!(user.selectable);
    assert!(user.preview.as_deref().unwrap().chars().count() <= 160);
    let too_large = list
        .candidates
        .iter()
        .find(|c| c.kind == "tool_result" && c.bytes > 4_096)
        .expect("the over-cap tool result is listed");
    assert!(!too_large.selectable);
    assert_eq!(too_large.reason.as_deref(), Some("too_large"));
    let decision = list
        .candidates
        .iter()
        .find(|c| c.kind == "decision")
        .unwrap();
    assert_eq!(decision.source, "decision");
    assert_eq!(
        decision.label.as_deref(),
        Some("Notification default policy")
    );
    let plan = list
        .candidates
        .iter()
        .find(|c| c.kind == "plan_snapshot")
        .unwrap();
    assert!(plan.selectable);
    assert_eq!(plan.source, "plan");
    let instruction = list
        .candidates
        .iter()
        .find(|c| c.kind == "instruction")
        .unwrap();
    assert_eq!(instruction.reference, "AGENTS.md");
    // No full recorded text, secret or over-cap body leaves the list.
    let text = serde_json::to_string(&list).unwrap();
    assert!(!text.contains("FULL_CANARY"));
    assert!(!text.contains("TOOL_CANARY"));
    assert!(!text.contains("ghp_"));
}

#[tokio::test]
async fn candidate_list_is_capped_at_40_and_reports_total_and_truncation() {
    let f = fixture().await;
    let w = &f.w;
    for index in 0..45 {
        message(
            w,
            &f.worker,
            "user",
            &format!("m-{index}"),
            &format!("Recorded message {index}."),
        );
    }
    compaction(w, &f.worker, None);
    let list = candidates(w, &f.worker);
    assert_eq!(list.candidates.len(), 40);
    assert!(
        list.total >= 45,
        "total counts listed candidates before the cap: {}",
        list.total
    );
    assert!(list.truncated);
}

#[tokio::test]
async fn select_and_cancel_are_idempotent_and_enforce_one_pending_and_caps() {
    let f = fixture().await;
    let w = &f.w;
    message(
        w,
        &f.worker,
        "user",
        "u1",
        "Restore this recorded user message.",
    );
    message(
        w,
        &f.worker,
        "assistant",
        "a1",
        "Restore this recorded assistant reply.",
    );
    compaction(w, &f.worker, None);
    let list = candidates(w, &f.worker);
    let picked: Vec<_> = list
        .candidates
        .iter()
        .filter(|c| c.selectable && matches!(c.kind.as_str(), "user_text" | "assistant_text"))
        .take(2)
        .collect();
    assert_eq!(picked.len(), 2);
    let request = select_request(&f.worker, &list.episode, "sel-a", &picked);
    let selected = w
        .core
        .crew_context_restore_select(&w.lead, &request)
        .unwrap();
    assert_eq!(selected.state, "requested");
    assert_eq!(selected.selection_id, "sel-a");
    assert_eq!(selected.item_count, 2);
    assert!(selected.bytes > 0);
    assert_eq!(selected.items.len(), 2);
    assert!(selected.items[0].source_digest.is_some());
    // Idempotent replay of the same selection id; no second event.
    let replay = w
        .core
        .crew_context_restore_select(&w.lead, &request)
        .unwrap();
    assert_eq!(replay.selection_id, "sel-a");
    assert_eq!(replay.state, "requested");
    let events = w.core.store.thread_event_tail(&f.worker, 500).unwrap();
    let is_restore = |row: &&orbyn_contracts::ThreadEvent| matches!(&row.event, AgUiEvent::Custom { name, .. } if name == "crew.context_restore");
    let requested: Vec<_> = events.iter().filter(is_restore).collect();
    assert_eq!(requested.len(), 1, "one requested audit event");
    let audit = serde_json::to_string(&requested[0].event).unwrap();
    assert!(
        !audit.contains("Restore this recorded"),
        "no content in the audit event"
    );
    // A different pending selection is refused 409.
    let other = select_request(&f.worker, &list.episode, "sel-b", &picked);
    let Err(CoreError::Refused {
        status: 409,
        code: "restore_pending",
        ..
    }) = w.core.crew_context_restore_select(&w.lead, &other)
    else {
        panic!("a second pending selection must be refused");
    };
    // Cancel is idempotent; a new selection is allowed afterwards.
    let cancel = CancelContextRestoreRequest {
        worker_thread_id: f.worker.clone(),
        episode: list.episode.clone(),
        selection_id: "sel-a".into(),
    };
    let cancelled = w
        .core
        .crew_context_restore_cancel(&w.lead, &cancel)
        .unwrap();
    assert_eq!(cancelled.state, "cancelled");
    let again = w
        .core
        .crew_context_restore_cancel(&w.lead, &cancel)
        .unwrap();
    assert_eq!(again.state, "cancelled");
    let next = select_request(&f.worker, &list.episode, "sel-c", &picked[..1]);
    let selected = w.core.crew_context_restore_select(&w.lead, &next).unwrap();
    assert_eq!(selected.state, "requested");
    assert_eq!(selected.selection_id, "sel-c");
    // Late retries for A must not return C's metadata or change its pending state.
    for retry in [
        w.core
            .crew_context_restore_select(&w.lead, &request)
            .unwrap(),
        w.core
            .crew_context_restore_cancel(&w.lead, &cancel)
            .unwrap(),
    ] {
        assert_eq!(retry.selection_id, "sel-a");
        assert_eq!(retry.state, "cancelled");
        assert_eq!(retry.requested_at, cancelled.requested_at);
        assert_eq!(retry.item_count, 2);
    }
    let events = w.core.store.thread_event_tail(&f.worker, 500).unwrap();
    assert_eq!(
        events.iter().filter(is_restore).count(),
        3,
        "retries add no audit events"
    );
    let pending = crate::crew::channel_runner::context_restore::read_state(&events).unwrap();
    assert_eq!(pending.selection_id, "sel-c");
    assert_eq!(pending.state, "requested");
    assert_eq!(pending.item_count, 1);
    let cancel_c = CancelContextRestoreRequest {
        worker_thread_id: f.worker.clone(),
        episode: list.episode.clone(),
        selection_id: "sel-c".into(),
    };
    w.core
        .crew_context_restore_cancel(&w.lead, &cancel_c)
        .unwrap();
    // Digest mismatch and too_large are refused 422, never silently trimmed.
    let mut bad = select_request(&f.worker, &list.episode, "sel-d", &picked[..1]);
    bad.items[0].source_digest = "0".repeat(64);
    let Err(CoreError::Refused {
        status: 422,
        code: "restore_item_unavailable",
        ..
    }) = w.core.crew_context_restore_select(&w.lead, &bad)
    else {
        panic!("a stale digest must be refused");
    };
    let foreign = select_request("not-a-worker", &list.episode, "sel-x", &picked[..1]);
    assert!(matches!(
        w.core.crew_context_restore_select(&w.lead, &foreign),
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn selection_is_over_cap_refused_and_too_large_item_refused() {
    let f = fixture().await;
    let w = &f.w;
    for index in 0..8 {
        append(
            w,
            &f.worker,
            &AgUiEvent::ToolCallResult {
                message_id: format!("t{index}"),
                tool_call_id: format!("call-{index}"),
                content: format!("Recorded output {index} {} end", "z".repeat(3_000)),
                role: Some("tool".into()),
            },
        );
    }
    append(
        w,
        &f.worker,
        &AgUiEvent::ToolCallResult {
            message_id: "huge".into(),
            tool_call_id: "call-huge".into(),
            content: "q".repeat(5_000),
            role: Some("tool".into()),
        },
    );
    compaction(w, &f.worker, None);
    let list = candidates(w, &f.worker);
    let selectable: Vec<_> = list
        .candidates
        .iter()
        .filter(|c| c.kind == "tool_result" && c.selectable)
        .collect();
    assert_eq!(selectable.len(), 8);
    let request = select_request(&f.worker, &list.episode, "sel-cap", &selectable);
    let Err(CoreError::Refused {
        code: "restore_over_cap",
        detail,
        ..
    }) = w.core.crew_context_restore_select(&w.lead, &request)
    else {
        panic!("an over-cap selection must be refused");
    };
    let _ = detail;
    let too_large = list
        .candidates
        .iter()
        .find(|c| c.kind == "tool_result" && c.reason.as_deref() == Some("too_large"))
        .unwrap();
    let bad = select_request(&f.worker, &list.episode, "sel-big", &[too_large]);
    let Err(CoreError::Refused {
        status: 422,
        code: "restore_item_unavailable",
        message,
        ..
    }) = w.core.crew_context_restore_select(&w.lead, &bad)
    else {
        panic!("a too-large item must be refused");
    };
    assert!(
        message.contains("4 KiB"),
        "too-large refusal must surface the 4 KiB message, got: {message}"
    );
    let thread = w.core.store.thread(&f.worker).unwrap();
    assert!(
        !w.core
            .crew_turn_context(&thread, "Continue.", &[])
            .unwrap_or_default()
            .contains("crew_restored_context")
    );
}
