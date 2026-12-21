//! Unit tests for AG-UI item extraction, 5-tier priority selection, and store handoffs.

use orbyn_contracts::{AgUiEvent, HistoricalItem, HistoricalItemKind, RunState, ThreadEvent};
use serde_json::json;

use crate::AuditRecord;
use crate::tests::{admit, fixture};
use crate::threads::checkpoints::budget::{
    DEFAULT_HANDOFF_TOKEN_CAP, FALLBACK_MODEL_WINDOW_TOKENS, HandoffBudget, MIN_WORK_RESERVE_TOKENS,
};
use crate::threads::checkpoints::selector::{
    COMMAND_OUTPUT_TAIL_CHARS, MAX_OMITTED_ITEM_IDS, extract_historical_items, select_history,
};

fn ev(seq: i64, run_id: Option<&str>, event: AgUiEvent) -> ThreadEvent {
    ThreadEvent {
        seq,
        thread_id: "thread-1".into(),
        run_id: run_id.map(str::to_owned),
        ts: format!("2026-12-21T00:00:{seq:02}Z"),
        event,
    }
}

fn item(id: &str, kind: HistoricalItemKind, seq: i64, text: &str) -> HistoricalItem {
    let role = match kind {
        HistoricalItemKind::UserMessage => Some("user".into()),
        HistoricalItemKind::AssistantMessage => Some("assistant".into()),
        _ => None,
    };
    HistoricalItem {
        id: id.into(),
        kind,
        role,
        thread_id: "thread-1".into(),
        run_id: Some("run-1".into()),
        seq,
        ts: format!("2026-12-21T00:00:{seq:02}Z"),
        text: text.into(),
        status: None,
        truncated: false,
    }
}

fn budget_bytes(available_bytes: usize) -> HandoffBudget {
    HandoffBudget {
        available_tokens: (available_bytes as u64).div_ceil(4),
        available_bytes,
        model_window_tokens: FALLBACK_MODEL_WINDOW_TOKENS,
        prompt_tokens: 100,
        attachment_tokens: 0,
        work_reserve_tokens: MIN_WORK_RESERVE_TOKENS,
        native_used_tokens: 0,
        token_cap: DEFAULT_HANDOFF_TOKEN_CAP,
    }
}

#[test]
fn extract_historical_items_covers_all_kinds_caps_commands_and_excludes_noise() {
    let long_output = format!("head-{}", "🦀日本語".repeat(600));
    let events = vec![
        ev(
            1,
            Some("r1"),
            AgUiEvent::TextMessageStart {
                message_id: "u1".into(),
                role: "user".into(),
            },
        ),
        ev(
            2,
            Some("r1"),
            AgUiEvent::TextMessageContent {
                message_id: "u1".into(),
                delta: "Fix tests".into(),
            },
        ),
        ev(
            3,
            Some("r1"),
            AgUiEvent::ReasoningMessageStart {
                message_id: "rsn".into(),
                role: "reasoning".into(),
            },
        ),
        ev(
            4,
            Some("r1"),
            AgUiEvent::ReasoningMessageContent {
                message_id: "rsn".into(),
                delta: "SECRET_REASONING".into(),
            },
        ),
        ev(
            5,
            Some("r1"),
            AgUiEvent::ToolCallStart {
                tool_call_id: "tc-read".into(),
                tool_call_name: "Read".into(),
            },
        ),
        ev(
            6,
            Some("r1"),
            AgUiEvent::ToolCallArgs {
                tool_call_id: "tc-read".into(),
                delta: r#"{"raw":"GENERIC_JSON_BLOB"}"#.into(),
            },
        ),
        ev(
            7,
            Some("r1"),
            AgUiEvent::ToolCallResult {
                message_id: "mr".into(),
                tool_call_id: "tc-read".into(),
                content: "GENERIC_RESULT_BLOB".into(),
                role: Some("tool".into()),
            },
        ),
        ev(
            8,
            Some("r1"),
            AgUiEvent::Custom {
                name: "user.attachments".into(),
                value: json!({ "attachments": [{ "data": "BINARY_IMAGE" }] }),
            },
        ),
        ev(
            9,
            Some("r1"),
            AgUiEvent::ToolCallStart {
                tool_call_id: "tc-cmd".into(),
                tool_call_name: "Bash".into(),
            },
        ),
        ev(
            10,
            Some("r1"),
            AgUiEvent::ToolCallArgs {
                tool_call_id: "tc-cmd".into(),
                delta: r#"{"command":"cargo test -p orbyn-store"}"#.into(),
            },
        ),
        ev(
            11,
            Some("r1"),
            AgUiEvent::Custom {
                name: "tool.finished".into(),
                value: json!({ "toolCallId": "tc-cmd", "exitCode": 0 }),
            },
        ),
        ev(
            12,
            Some("r1"),
            AgUiEvent::ToolCallResult {
                message_id: "mc".into(),
                tool_call_id: "tc-cmd".into(),
                content: long_output,
                role: Some("tool".into()),
            },
        ),
        ev(
            13,
            Some("r1"),
            AgUiEvent::ToolCallStart {
                tool_call_id: "tc-edit".into(),
                tool_call_name: "Edit".into(),
            },
        ),
        ev(
            14,
            Some("r1"),
            AgUiEvent::ToolCallArgs {
                tool_call_id: "tc-edit".into(),
                delta: r#"{"file_path":"src/lib.rs"}"#.into(),
            },
        ),
        ev(
            15,
            Some("r1"),
            AgUiEvent::Custom {
                name: "tool.outcome".into(),
                value: json!({ "toolCallId": "tc-edit", "outcome": "success" }),
            },
        ),
        ev(
            16,
            Some("r1"),
            AgUiEvent::Custom {
                name: "context.pin".into(),
                value: json!({ "id": "pin-arch", "text": "Never use unsafe" }),
            },
        ),
        ev(
            17,
            Some("r1"),
            AgUiEvent::Custom {
                name: "plan.updated".into(),
                value: json!({ "steps": [{ "title": "Add budget", "status": "completed" }] }),
            },
        ),
        ev(
            18,
            Some("r1"),
            AgUiEvent::TextMessageStart {
                message_id: "proposed-plan-1".into(),
                role: "assistant".into(),
            },
        ),
        ev(
            19,
            Some("r1"),
            AgUiEvent::TextMessageContent {
                message_id: "proposed-plan-1".into(),
                delta: "<proposed_plan>\n# Ship Phase 2\n</proposed_plan>".into(),
            },
        ),
        ev(
            20,
            Some("r1"),
            AgUiEvent::RunError {
                message: "Network timeout".into(),
                code: Some("timeout".into()),
            },
        ),
        ev(
            21,
            Some("r1"),
            AgUiEvent::RunFinished {
                thread_id: "thread-1".into(),
                run_id: "r1".into(),
                outcome: Some(json!({ "type": "interrupt", "interrupts": ["user_stop"] })),
            },
        ),
    ];

    let items = extract_historical_items("thread-1", &events);
    let kinds: Vec<HistoricalItemKind> = items.iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        vec![
            HistoricalItemKind::UserMessage,
            HistoricalItemKind::CommandExecution,
            HistoricalItemKind::FileChange,
            HistoricalItemKind::PinnedConstraint,
            HistoricalItemKind::ActivePlan,
            HistoricalItemKind::ProposedPlan,
            HistoricalItemKind::Error,
            HistoricalItemKind::RunInterruptResult,
        ]
    );

    let joined: String = items
        .iter()
        .map(|i| i.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!joined.contains("SECRET_REASONING"));
    assert!(!joined.contains("GENERIC_JSON_BLOB"));
    assert!(!joined.contains("GENERIC_RESULT_BLOB"));
    assert!(!joined.contains("BINARY_IMAGE"));

    let cmd = items
        .iter()
        .find(|i| i.kind == HistoricalItemKind::CommandExecution)
        .unwrap();
    assert!(cmd.truncated);
    assert!(cmd.text.contains("cargo test -p orbyn-store"));
    assert!(cmd.text.contains("exit 0"));
    assert!(!cmd.text.contains("head-"));
    let output_tail = cmd.text.split_once('\n').unwrap().1;
    assert_eq!(output_tail.chars().count(), COMMAND_OUTPUT_TAIL_CHARS);

    let file_change = items
        .iter()
        .find(|i| i.kind == HistoricalItemKind::FileChange)
        .unwrap();
    assert!(file_change.text.contains("src/lib.rs"));
    assert!(file_change.text.contains("success"));
}

#[test]
fn select_history_enforces_five_tier_priority_and_chronological_rendering() {
    let pad = "x".repeat(40);
    let items = vec![
        item(
            "u1",
            HistoricalItemKind::UserMessage,
            1,
            &format!("first-request-01-{pad}"),
        ),
        item(
            "a1",
            HistoricalItemKind::AssistantMessage,
            2,
            &format!("old-assistant-02-{pad}"),
        ),
        item(
            "c1",
            HistoricalItemKind::CommandExecution,
            3,
            &format!("old-command-03-{pad}"),
        ),
        item(
            "u2",
            HistoricalItemKind::UserMessage,
            4,
            &format!("mid-user-04-{pad}"),
        ),
        item(
            "a2",
            HistoricalItemKind::AssistantMessage,
            5,
            &format!("mid-assistant-05-{pad}"),
        ),
        item(
            "c2",
            HistoricalItemKind::CommandExecution,
            6,
            &format!("mid-command-06-{pad}"),
        ),
        item(
            "f1",
            HistoricalItemKind::FileChange,
            7,
            &format!("latest-activity-07-{pad}"),
        ),
        item(
            "u3",
            HistoricalItemKind::UserMessage,
            8,
            &format!("latest-user-08-{pad}"),
        ),
        item(
            "a3",
            HistoricalItemKind::AssistantMessage,
            9,
            &format!("latest-assistant-09-{pad}"),
        ),
    ];
    let pinned = vec![item(
        "pin1",
        HistoricalItemKind::PinnedConstraint,
        0,
        &format!("keep-sql-additive-{pad}"),
    )];
    let active_plan = item(
        "plan1",
        HistoricalItemKind::ActivePlan,
        10,
        &format!("step-1-complete-{pad}"),
    );

    // Each item is ~68-74 bytes (total ~790 bytes). With 720-byte budget, coverage header takes
    // ~170 bytes leaving ~550 bytes (~7 items): Tier 1 (u3, a3), Tier 2 (u1, pin1, plan1),
    // Tier 3 (f1), and newest Tier 4 (a2), dropping older Tier 4 (u2, a1) and Tier 5 (c2, c1).
    let selected = select_history(
        "t-prio",
        &items,
        &pinned,
        Some(&active_plan),
        &budget_bytes(720),
    );
    let ids: Vec<&str> = selected
        .included_items
        .iter()
        .map(|i| i.id.as_str())
        .collect();
    assert!(ids.contains(&"u3"), "Tier 1 latest user: {ids:?}");
    assert!(ids.contains(&"a3"), "Tier 1 latest assistant: {ids:?}");
    assert!(ids.contains(&"u1"), "Tier 2 first user: {ids:?}");
    assert!(ids.contains(&"pin1"), "Tier 2 pinned: {ids:?}");
    assert!(ids.contains(&"plan1"), "Tier 2 active plan: {ids:?}");
    assert!(ids.contains(&"f1"), "Tier 3 latest activity: {ids:?}");
    assert!(ids.contains(&"a2"), "Tier 4 newest assistant: {ids:?}");
    assert!(
        !ids.contains(&"c1"),
        "Tier 5 oldest command omitted: {ids:?}"
    );
    assert!(
        !ids.contains(&"c2"),
        "Tier 5 older command omitted: {ids:?}"
    );
    assert!(
        !ids.contains(&"a1"),
        "Tier 4 oldest assistant omitted: {ids:?}"
    );

    let pin_pos = selected.summary_text.find("keep-sql-additive-").unwrap();
    let plan_pos = selected.summary_text.find("step-1-complete-").unwrap();
    let u1_pos = selected.summary_text.find("first-request-01-").unwrap();
    let a2_pos = selected.summary_text.find("mid-assistant-05-").unwrap();
    let f1_pos = selected.summary_text.find("latest-activity-07-").unwrap();
    let u3_pos = selected.summary_text.find("latest-user-08-").unwrap();
    let a3_pos = selected.summary_text.find("latest-assistant-09-").unwrap();
    assert!(pin_pos < u1_pos && plan_pos < u1_pos);
    assert!(u1_pos < a2_pos && a2_pos < f1_pos && f1_pos < u3_pos && u3_pos < a3_pos);

    assert!(selected.omitted_count >= 3);
    assert!(selected.summary_text.contains(
        "Use orbyn_thread_read({ thread_id: \"t-prio\", view: \"item\", item_id: \"<id>\", max_chars_per_item: 4000 }) to inspect omitted items."
    ));
    assert!(selected.summary_text.len() <= 720);
    assert!(selected.estimated_tokens <= selected.token_budget);
}

#[test]
fn select_history_respects_byte_budget_with_20_plus_omitted_ids_and_utf8_safety() {
    let mut candidates = Vec::new();
    for seq in 1..=45 {
        let text = format!("Turn {seq}: 🦀你好世界🚀 {}", "漢".repeat(60));
        let kind = if seq % 2 == 1 {
            HistoricalItemKind::UserMessage
        } else {
            HistoricalItemKind::AssistantMessage
        };
        candidates.push(item(&format!("item-{seq:02}"), kind, seq, &text));
    }

    for available_bytes in [64_usize, 220, 600, 1_500, 4_096] {
        let budget = budget_bytes(available_bytes);
        let selected = select_history("thread-utf8", &candidates, &[], None, &budget);
        assert!(selected.summary_text.len() <= budget.available_bytes);
        assert!(selected.estimated_tokens <= budget.available_tokens);
        assert!(std::str::from_utf8(selected.summary_text.as_bytes()).is_ok());

        if available_bytes >= 600 {
            assert!(selected.omitted_count >= 20);
            assert_eq!(selected.omitted_item_ids.len(), MAX_OMITTED_ITEM_IDS);
            assert!(selected.summary_text.contains(
                "Use orbyn_thread_read({ thread_id: \"thread-utf8\", view: \"item\", item_id: \"<id>\", max_chars_per_item: 4000 }) to inspect omitted items."
            ));
        }
    }

    let huge_utf8 = vec![item(
        "huge-1",
        HistoricalItemKind::UserMessage,
        1,
        &"🦀漢🎉".repeat(500),
    )];
    let tight = budget_bytes(101);
    let selected = select_history("thread-utf8", &huge_utf8, &[], None, &tight);
    assert!(selected.summary_text.len() <= 101);
    assert!(selected.estimated_tokens <= tight.available_tokens);
    assert!(selected.included_items[0].truncated);

    // Manually constructed budget where available_tokens * 4 < available_bytes still obeys both.
    let mut skewed = budget_bytes(500);
    skewed.available_tokens = 25;
    let selected_skewed = select_history("thread-utf8", &candidates, &[], None, &skewed);
    assert!(selected_skewed.summary_text.len() <= 100);
    assert!(selected_skewed.estimated_tokens <= 25);
}

fn append_assistant_run(
    store: &crate::Store,
    thread_id: &str,
    msg_id: &str,
    text: &str,
) -> orbyn_contracts::Run {
    let run = admit(store, thread_id).unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    store
        .append_run_event(
            &run.id,
            &AgUiEvent::TextMessageStart {
                message_id: msg_id.into(),
                role: "assistant".into(),
            },
        )
        .unwrap();
    store
        .append_run_event(
            &run.id,
            &AgUiEvent::TextMessageContent {
                message_id: msg_id.into(),
                delta: text.into(),
            },
        )
        .unwrap();
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    run
}

#[test]
fn store_extract_and_build_selected_handoff_respect_clear_rewind_and_excluded_runs() {
    let f = fixture();
    let _r1 = append_assistant_run(&f.store, &f.thread, "m1", "before-clear");

    f.store
        .append_thread_event(
            &f.thread,
            &AgUiEvent::Custom {
                name: "thread.cleared".into(),
                value: json!({}),
            },
        )
        .unwrap();

    let r2 = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r2.id).unwrap();
    f.store.mark_running(&r2.id).unwrap();
    f.store
        .append_run_event(
            &r2.id,
            &AgUiEvent::Custom {
                name: "context.pin".into(),
                value: json!({ "id": "pin-1", "text": "Keep deterministic order" }),
            },
        )
        .unwrap();
    f.store
        .append_run_event(
            &r2.id,
            &AgUiEvent::TextMessageStart {
                message_id: "m2".into(),
                role: "assistant".into(),
            },
        )
        .unwrap();
    f.store
        .append_run_event(
            &r2.id,
            &AgUiEvent::TextMessageContent {
                message_id: "m2".into(),
                delta: "kept-after-clear".into(),
            },
        )
        .unwrap();
    f.store
        .finish_run(&r2.id, RunState::Completed, None)
        .unwrap();
    let keep_through = f.store.latest_seq(&f.thread).unwrap();

    let r3 = append_assistant_run(&f.store, &f.thread, "m3", "rewound-out");
    f.store
        .record_rewind(
            &f.thread,
            keep_through,
            Some("h"),
            None,
            &AuditRecord {
                actor: "tester".into(),
                action: "thread.rewind".into(),
                target: f.thread.clone(),
                decision: None,
                source: "user".into(),
                thread_id: Some(f.thread.clone()),
                run_id: Some(r3.id),
                detail: json!({}),
            },
            false,
        )
        .unwrap();

    let r4 = append_assistant_run(&f.store, &f.thread, "m4", "excluded-run-reply");

    let latest = f.store.latest_seq(&f.thread).unwrap();
    let selected = f
        .store
        .build_selected_handoff(
            &f.thread,
            latest,
            std::slice::from_ref(&r4.id),
            &budget_bytes(16_000),
        )
        .unwrap();

    assert!(selected.summary_text.contains("Keep deterministic order"));
    assert!(selected.summary_text.contains("kept-after-clear"));
    assert!(!selected.summary_text.contains("before-clear"));
    assert!(!selected.summary_text.contains("rewound-out"));
    assert!(!selected.summary_text.contains("excluded-run-reply"));
}
