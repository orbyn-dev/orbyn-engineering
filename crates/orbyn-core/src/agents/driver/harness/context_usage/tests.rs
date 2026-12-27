use std::sync::Arc;

use orbyn_contracts::{ActionKind, AgUiEvent, PolicyDecision, PolicyEffect, Question};
use orbyn_harness::{
    ContextBudget, ContextItemKind, NormalizedUsage, PriceCard, StepReceiptKey, StepReceiptState,
    UsageDelta,
};
use orbyn_store::{Admission, NewApproval, NewProject, NewThread, Store};
use orbyn_util::testing::TempDir;
use serde_json::json;

use super::{
    build_harness_context_from_store, build_harness_context_from_store_with_scan_limits,
    to_thread_usage,
};
use crate::agents::driver::harness::receipts::StepReceiptCoordinator;

fn setup_store() -> (TempDir, Arc<Store>, String, String) {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-ctx").unwrap());
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "harness-context-usage".into(),
            engine: "codex".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "resume context",
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    (dir, store, thread.id, run.id)
}

fn append_msg(store: &Store, run_id: &str, id: &str, role: &str, delta: &str) {
    store
        .append_run_event(
            run_id,
            &AgUiEvent::TextMessageStart {
                message_id: id.into(),
                role: role.into(),
            },
        )
        .unwrap();
    store
        .append_run_event(
            run_id,
            &AgUiEvent::TextMessageContent {
                message_id: id.into(),
                delta: delta.into(),
            },
        )
        .unwrap();
}

#[test]
fn build_context_from_store_preserves_working_set_redacts_grants_and_records_omissions() {
    let (_dir, store, thread_id, run_id) = setup_store();
    append_msg(&store, &run_id, "m-old", "user", &"X".repeat(600));
    append_msg(&store, &run_id, "m-recent", "assistant", "Latest update");

    store
        .create_question(
            "q-open-1",
            &run_id,
            &[Question {
                id: "q1".into(),
                header: "Budget".into(),
                question: "Confirm hard spend cap?".into(),
                options: vec![],
                multi_select: false,
                allow_other: true,
                secret: false,
            }],
        )
        .unwrap();

    store
        .create_approval(NewApproval {
            id: "apr-1".into(),
            run_id: run_id.clone(),
            engine: "codex".into(),
            kind: ActionKind::FileChange,
            target: "crates/orbyn-harness/src/lib.rs".into(),
            summary: "Allow edit".into(),
            detail: json!({"token": "sk-live-secret-do-not-expose-999"}),
            decision: PolicyDecision {
                effect: PolicyEffect::Ask,
                rule_id: None,
                source: "test".into(),
                reason: "approval required".into(),
            },
            via: None,
        })
        .unwrap();
    store
        .decide_approval("apr-1", true, false, "tester")
        .unwrap();

    let coord = StepReceiptCoordinator::new(Arc::clone(&store));
    let key = StepReceiptKey {
        run_id: run_id.clone(),
        step_index: 0,
        call_id: "call-1".into(),
    };
    let intent = coord
        .persist_intent(
            key.clone(),
            "read_file",
            &json!({"path": "src/lib.rs"}),
            1,
            Some("rev-0".into()),
        )
        .unwrap();
    coord.mark_dispatched(&key, &intent.request_digest).unwrap();
    coord
        .record_outcome(
            &key,
            &intent.request_digest,
            StepReceiptState::Completed,
            Some(&"Y".repeat(300)),
            Some("rev-after"),
        )
        .unwrap();

    let before = store.events_after(&thread_id, 0, 100).unwrap().len();
    let budget = ContextBudget {
        max_bytes: 500,
        max_tool_output_bytes: 120,
        max_compaction_retries: 1,
    };
    let assembled = build_harness_context_from_store(
        &store,
        &thread_id,
        &run_id,
        Some("Ship bounded context"),
        &["Keep unknown usage as None".into()],
        &budget,
    )
    .unwrap();

    assert!(assembled.original_history_preserved);
    assert!(
        assembled
            .items
            .iter()
            .any(|i| i.kind == ContextItemKind::ActiveGoal)
    );
    assert!(
        assembled
            .items
            .iter()
            .any(|i| i.kind == ContextItemKind::Constraint)
    );
    assert!(
        assembled
            .items
            .iter()
            .any(|i| i.kind == ContextItemKind::UnresolvedQuestion
                && i.content.contains("Confirm hard spend cap?"))
    );
    assert!(
        assembled
            .items
            .iter()
            .any(|i| i.kind == ContextItemKind::FileRevision && i.content.contains("rev-after"))
    );

    let grant = assembled
        .items
        .iter()
        .find(|i| i.kind == ContextItemKind::GrantRef)
        .expect("grant ref");
    assert!(grant.content.contains("grant_ref:approval:apr-1"));
    assert!(!grant.content.contains("sk-live-secret"));

    let tp = assembled
        .items
        .iter()
        .find(|i| i.kind == ContextItemKind::ToolPair)
        .expect("tool pair");
    assert!(tp.byte_len <= 120);
    assert!(
        assembled
            .omissions
            .iter()
            .any(|o| o.kind == ContextItemKind::ToolPair)
    );
    assert!(
        assembled
            .omissions
            .iter()
            .any(|o| o.item_id == "msg:m-old" && o.kind == ContextItemKind::HistoryMessage)
    );
    assert_eq!(
        before,
        store.events_after(&thread_id, 0, 100).unwrap().len()
    );
}

#[test]
fn to_thread_usage_maps_normalized_usage_and_preserves_unknown_semantics() {
    let mapped_unknown = to_thread_usage(&NormalizedUsage::default());
    assert_eq!(mapped_unknown.total_tokens, None);
    assert_eq!(mapped_unknown.context_window, None);
    assert_eq!(mapped_unknown.raw.get("input_tokens"), None);
    assert_eq!(mapped_unknown.raw.get("estimated_cost_usd"), None);

    let mut usage = NormalizedUsage::default();
    usage.merge_turn_usage(&UsageDelta {
        input_tokens: Some(1_200),
        output_tokens: Some(300),
        cached_read_tokens: Some(400),
        cache_write_tokens: None,
        reasoning_tokens: Some(100),
        total_tokens: Some(1_500),
    });
    usage.apply_pricing(&PriceCard {
        input_usd_per_million: Some(2.0),
        output_usd_per_million: Some(8.0),
        cached_read_usd_per_million: Some(0.5),
        price_source: Some("catalog-v1".into()),
        currency: Some("USD".into()),
        price_effective_date: Some("2026-06-01".into()),
        ..Default::default()
    });

    let mapped = to_thread_usage(&usage);
    assert_eq!(mapped.total_tokens, Some(1_500));
    assert_eq!(mapped.raw["input_tokens"], json!(1_200));
    assert_eq!(mapped.raw["output_tokens"], json!(300));
    assert_eq!(mapped.raw["cached_read_tokens"], json!(400));
    assert_eq!(mapped.raw.get("cache_write_tokens"), None);
    assert_eq!(mapped.raw["reasoning_tokens"], json!(100));
    assert_eq!(mapped.raw["price_source"], json!("catalog-v1"));
    assert!(mapped.raw["estimated_cost_usd"].as_f64().is_some());
}

#[test]
fn build_context_paginates_thread_events_and_records_omission_when_scan_cap_hit() {
    let (_dir, store, thread_id, run_id) = setup_store();
    for i in 1..=5 {
        append_msg(
            &store,
            &run_id,
            &format!("m-{i}"),
            "user",
            &format!("turn {i}"),
        );
    }

    // With page_size=2, max_pages=3 => scans 6 events (including initial run events + early
    // messages), leaving later messages unscanned and emitting an explicit scan-cap OmissionRecord.
    let truncated = build_harness_context_from_store_with_scan_limits(
        &store,
        &thread_id,
        &run_id,
        None,
        &[],
        &ContextBudget::default(),
        2,
        3,
    )
    .unwrap();
    assert!(truncated.items.iter().any(|i| i.id == "msg:m-1"));
    assert!(!truncated.items.iter().any(|i| i.id == "msg:m-5"));
    assert!(
        truncated
            .omissions
            .iter()
            .any(|o| o.reason.contains("thread event scan reached cap")),
        "expected scan-cap omission record, got {:?}",
        truncated.omissions
    );

    // With sufficient pages (page_size=3, max_pages=10), all 5 messages are read across
    // multiple pages with zero scan-cap omission.
    let complete = build_harness_context_from_store_with_scan_limits(
        &store,
        &thread_id,
        &run_id,
        None,
        &[],
        &ContextBudget::default(),
        3,
        10,
    )
    .unwrap();
    for i in 1..=5 {
        assert!(
            complete
                .items
                .iter()
                .any(|item| item.id == format!("msg:m-{i}"))
        );
    }
    assert!(
        !complete
            .omissions
            .iter()
            .any(|o| o.reason.contains("thread event scan reached cap"))
    );
}

#[test]
fn tool_continuations_bill_all_steps_but_only_the_last_occupies_context() {
    use orbyn_harness::CacheInputAccounting::{ExclusiveOfInput, InclusiveOfInput};
    let mut meter = super::TurnMeter::default();
    let delta = UsageDelta {
        input_tokens: Some(100),
        output_tokens: Some(20),
        cached_read_tokens: Some(30),
        ..Default::default()
    };
    meter.record(Some((delta.clone(), InclusiveOfInput)));
    meter.record(Some((delta, ExclusiveOfInput)));
    let usage = meter.finish(Some(512));
    assert_eq!(usage.total_tokens, Some(270));
    assert_eq!(usage.raw["context_used_tokens"], 150);
    assert_eq!(usage.context_window, Some(512));
}

#[test]
fn missing_final_usage_clears_occupancy_without_discarding_billed_steps() {
    let mut meter = super::TurnMeter::default();
    meter.record(Some((
        UsageDelta {
            total_tokens: Some(100),
            ..Default::default()
        },
        Default::default(),
    )));
    meter.record(None);
    let usage = meter.finish(None);
    assert_eq!(usage.total_tokens, Some(100));
    assert_eq!(usage.context_window, None);
    assert!(usage.raw["context_used_tokens"].is_null());
}
