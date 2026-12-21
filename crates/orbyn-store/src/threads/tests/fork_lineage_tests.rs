//! Tests for ancestor-chain fork lineage walking, ForkDeltaSummary, and SideChatContext.

use orbyn_contracts::{
    AgUiEvent, ContextHandoffStrategy, HistoricalItem, HistoricalItemKind, RunState,
};

use crate::tests::{admit, fixture};
use crate::threads::changes::Snapshot;
use crate::threads::checkpoints::fork_lineage::{SIDE_CHAT_FRAMING_MAX_CHARS, pack_handoff_items};
use crate::{AuditRecord, NewThread, Store};

fn complete_run(
    store: &Store,
    thread_id: &str,
    prompt: &str,
    assistant: &str,
    tools: &[(&str, &str, &str)],
) -> String {
    let run = store
        .admit_run(crate::Admission {
            thread_id,
            prompt,
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    for (idx, (name, args, result)) in tools.iter().enumerate() {
        let tc_id = format!("{}:tc:{idx}", run.id);
        store
            .append_run_event(
                &run.id,
                &AgUiEvent::ToolCallStart {
                    tool_call_id: tc_id.clone(),
                    tool_call_name: (*name).to_owned(),
                },
            )
            .unwrap();
        store
            .append_run_event(
                &run.id,
                &AgUiEvent::ToolCallArgs {
                    tool_call_id: tc_id.clone(),
                    delta: (*args).to_owned(),
                },
            )
            .unwrap();
        store
            .append_run_event(
                &run.id,
                &AgUiEvent::ToolCallResult {
                    message_id: format!("{tc_id}:res"),
                    tool_call_id: tc_id,
                    content: (*result).to_owned(),
                    role: Some("tool".into()),
                },
            )
            .unwrap();
    }
    let msg_id = format!("{}:reply", run.id);
    store
        .append_run_event(
            &run.id,
            &AgUiEvent::TextMessageStart {
                message_id: msg_id.clone(),
                role: "assistant".into(),
            },
        )
        .unwrap();
    store
        .append_run_event(
            &run.id,
            &AgUiEvent::TextMessageContent {
                message_id: msg_id.clone(),
                delta: assistant.to_owned(),
            },
        )
        .unwrap();
    store
        .append_run_event(&run.id, &AgUiEvent::TextMessageEnd { message_id: msg_id })
        .unwrap();
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    run.id
}

fn cancel_run(store: &Store, thread_id: &str, prompt: &str, assistant: &str) -> String {
    let run = admit(store, thread_id).unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    let msg_id = format!("{}:cancelled", run.id);
    store
        .append_run_event(
            &run.id,
            &AgUiEvent::TextMessageStart {
                message_id: msg_id.clone(),
                role: "assistant".into(),
            },
        )
        .unwrap();
    store
        .append_run_event(
            &run.id,
            &AgUiEvent::TextMessageContent {
                message_id: msg_id,
                delta: format!("{prompt} {assistant}"),
            },
        )
        .unwrap();
    store
        .finish_run(&run.id, RunState::Cancelled, None)
        .unwrap();
    run.id
}

fn append_clear(store: &Store, thread_id: &str) -> i64 {
    store
        .commit(|tx, appended| {
            let record = crate::insert_event(
                tx,
                appended,
                thread_id,
                None,
                &AgUiEvent::Custom {
                    name: "thread.cleared".into(),
                    value: serde_json::json!({}),
                },
            )?;
            Ok(record.seq)
        })
        .unwrap()
}

fn audit_rewind(thread_id: &str, run_id: &str) -> AuditRecord {
    AuditRecord {
        actor: "tester".into(),
        action: "thread.rewind".into(),
        target: thread_id.to_owned(),
        decision: None,
        source: "user".into(),
        thread_id: Some(thread_id.to_owned()),
        run_id: Some(run_id.to_owned()),
        detail: serde_json::json!({}),
    }
}

#[test]
fn fork_of_fork_lineage_walk_preserves_order_and_deduplicates_runs() {
    let f = fixture();
    let gp = f.store.thread(&f.thread).unwrap();
    let r_gp1 = complete_run(&f.store, &gp.id, "gp-prompt-1", "gp-reply-1", &[]);
    let fork_gp_through = f.store.latest_seq(&gp.id).unwrap();

    // Grandparent run after fork point must not leak into child/grandchild.
    let r_gp2_after = complete_run(&f.store, &gp.id, "gp-after-fork", "gp-after-reply", &[]);

    let parent = f
        .store
        .fork_thread(&gp, fork_gp_through, "Parent fork", "fork", None)
        .unwrap();
    let r_p1 = complete_run(
        &f.store,
        &parent.id,
        "parent-prompt-1",
        "parent-reply-1",
        &[("Bash", "{\"command\":\"cargo test\"}", "ok")],
    );
    let r_p_cancelled = cancel_run(&f.store, &parent.id, "parent-cancelled", "ignored");
    let fork_parent_through = f.store.latest_seq(&parent.id).unwrap();

    let child = f
        .store
        .fork_thread(&parent, fork_parent_through, "Child fork", "fork", None)
        .unwrap();
    let r_c1 = complete_run(&f.store, &child.id, "child-prompt-1", "child-reply-1", &[]);

    let items = f.store.read_fork_history_items(&child.id, None).unwrap();
    let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
    assert!(texts.contains(&"gp-prompt-1"));
    assert!(texts.contains(&"gp-reply-1"));
    assert!(texts.contains(&"parent-prompt-1"));
    assert!(texts.contains(&"parent-reply-1"));
    assert!(texts.contains(&"child-prompt-1"));
    assert!(texts.contains(&"child-reply-1"));
    assert!(!texts.iter().any(|t| t.contains("gp-after")));
    assert!(!texts.iter().any(|t| t.contains("parent-cancelled")));

    // Chronological order: gp -> parent -> child, and zero duplicated inherited runs.
    let gp_pos = texts.iter().position(|t| *t == "gp-reply-1").unwrap();
    let p_pos = texts.iter().position(|t| *t == "parent-reply-1").unwrap();
    let c_pos = texts.iter().position(|t| *t == "child-reply-1").unwrap();
    assert!(gp_pos < p_pos && p_pos < c_pos);

    let gp_run_items = items
        .iter()
        .filter(|i| i.run_id.as_deref() == Some(r_gp1.as_str()))
        .count();
    let p_run_items = items
        .iter()
        .filter(|i| i.run_id.as_deref() == Some(r_p1.as_str()))
        .count();
    let c_run_items = items
        .iter()
        .filter(|i| i.run_id.as_deref() == Some(r_c1.as_str()))
        .count();
    assert_eq!(gp_run_items, 2);
    assert_eq!(p_run_items, 3);
    assert_eq!(c_run_items, 2);
    assert!(!items.iter().any(|i| {
        matches!(
            i.run_id.as_deref(),
            Some(id) if id == r_gp2_after || id == r_p_cancelled
        )
    }));

    // Cycle guard rejects self-referential ancestor chains.
    f.store
        .writer()
        .execute(
            "UPDATE threads SET parent_thread_id = ?2, relation = 'fork' WHERE id = ?1",
            [&gp.id, &child.id],
        )
        .unwrap();
    assert!(f.store.read_fork_history_items(&child.id, None).is_err());
}

#[test]
fn clear_boundary_in_child_stops_ancestor_inheritance() {
    let f = fixture();
    let parent = f.store.thread(&f.thread).unwrap();
    complete_run(&f.store, &parent.id, "parent-secret", "parent-answer", &[]);
    let fork_through = f.store.latest_seq(&parent.id).unwrap();

    let child = f
        .store
        .fork_thread(&parent, fork_through, "Cleared child", "fork", None)
        .unwrap();
    complete_run(
        &f.store,
        &child.id,
        "child-pre-clear",
        "pre-clear-reply",
        &[],
    );
    let seq_before_clear = f.store.latest_seq(&child.id).unwrap();

    append_clear(&f.store, &child.id);
    complete_run(
        &f.store,
        &child.id,
        "child-post-clear",
        "post-clear-reply",
        &[],
    );

    let after_clear = f.store.read_fork_history_items(&child.id, None).unwrap();
    let after_texts: Vec<&str> = after_clear.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(after_texts, vec!["child-post-clear", "post-clear-reply"]);

    // A grandchild forked after the clear also stops at the child's clear boundary.
    let grandchild_through = f.store.latest_seq(&child.id).unwrap();
    let grandchild = f
        .store
        .fork_thread(&child, grandchild_through, "Grandchild", "fork", None)
        .unwrap();
    complete_run(&f.store, &grandchild.id, "gc-turn", "gc-reply", &[]);
    let gc_items = f
        .store
        .read_fork_history_items(&grandchild.id, None)
        .unwrap();
    let gc_texts: Vec<&str> = gc_items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(
        gc_texts,
        vec![
            "child-post-clear",
            "post-clear-reply",
            "gc-turn",
            "gc-reply"
        ]
    );

    // Explicit through_seq before the clear still sees pre-clear lineage.
    let pre_clear = f
        .store
        .read_fork_history_items(&child.id, Some(seq_before_clear))
        .unwrap();
    assert!(pre_clear.iter().any(|i| i.text == "parent-answer"));
    assert!(pre_clear.iter().any(|i| i.text == "pre-clear-reply"));
}

#[test]
fn rewind_with_handoff_on_forked_thread_trims_lineage_and_delta() {
    let f = fixture();
    let parent = f.store.thread(&f.thread).unwrap();
    let r_p1 = complete_run(&f.store, &parent.id, "parent-1", "parent-reply-1", &[]);
    let fork_through = f.store.latest_seq(&parent.id).unwrap();

    let child = f
        .store
        .fork_thread(&parent, fork_through, "Rewound fork", "fork", None)
        .unwrap();
    let r_c1 = complete_run(&f.store, &child.id, "child-keep", "child-keep-reply", &[]);
    let keep_through = f.store.last_seq_of_run(&child.id, &r_c1).unwrap();
    let r_c2 = complete_run(&f.store, &child.id, "child-drop", "child-drop-reply", &[]);

    f.store
        .record_rewind(
            &child.id,
            keep_through,
            Some("rewound handoff"),
            None,
            &audit_rewind(&child.id, &r_c2),
            false,
        )
        .unwrap();

    let items = f.store.read_fork_history_items(&child.id, None).unwrap();
    let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(
        texts,
        vec![
            "parent-1",
            "parent-reply-1",
            "child-keep",
            "child-keep-reply"
        ]
    );

    let delta = f.store.build_fork_delta_summary(&child.id).unwrap();
    assert_eq!(delta.strategy, ContextHandoffStrategy::ForkDeltaSummary);
    assert!(delta.summary_text.contains("child-keep"));
    assert!(!delta.summary_text.contains("parent-1"));
    assert!(!delta.summary_text.contains("child-drop"));

    // Rewinding a fork past the fork boundary caps inherited parent history too.
    let before_parent_reply = f.store.seq_before_run(&parent.id, &r_p1).unwrap();
    f.store
        .record_rewind(
            &child.id,
            before_parent_reply,
            Some("rewound past fork"),
            None,
            &audit_rewind(&child.id, &r_c1),
            false,
        )
        .unwrap();
    assert!(
        f.store
            .read_fork_history_items(&child.id, None)
            .unwrap()
            .is_empty()
    );
    assert!(
        f.store
            .build_fork_delta_summary(&child.id)
            .unwrap()
            .included_items
            .is_empty()
    );
}

#[test]
fn fork_delta_summary_excludes_parent_turns_and_keeps_only_branch_delta() {
    let f = fixture();
    let parent = f.store.thread(&f.thread).unwrap();
    complete_run(&f.store, &parent.id, "parent-turn-1", "parent-reply-1", &[]);
    let fork_through = f.store.latest_seq(&parent.id).unwrap();

    let fork = f
        .store
        .fork_thread(&parent, fork_through, "Branch", "fork", None)
        .unwrap();

    // Parent advances independently after branching.
    complete_run(&f.store, &parent.id, "parent-turn-2", "parent-reply-2", &[]);

    let empty_delta = f.store.build_fork_delta_summary(&fork.id).unwrap();
    assert_eq!(
        empty_delta.strategy,
        ContextHandoffStrategy::ForkDeltaSummary
    );
    assert!(empty_delta.included_items.is_empty());
    assert!(empty_delta.summary_text.is_empty());

    complete_run(
        &f.store,
        &fork.id,
        "fork-feature-prompt",
        "fork-feature-done",
        &[("Edit", "{\"file_path\":\"src/lib.rs\"}", "updated")],
    );
    cancel_run(&f.store, &fork.id, "fork-aborted", "never-ship");

    let delta = f.store.build_fork_delta_summary(&fork.id).unwrap();
    assert_eq!(delta.strategy, ContextHandoffStrategy::ForkDeltaSummary);
    assert_eq!(delta.thread_id, fork.id);
    assert!(
        delta
            .included_items
            .iter()
            .all(|item| item.thread_id == fork.id)
    );
    assert!(delta.summary_text.contains("fork-feature-prompt"));
    assert!(delta.summary_text.contains("fork-feature-done"));
    assert!(delta.summary_text.contains("src/lib.rs"));
    assert!(!delta.summary_text.contains("parent-turn-1"));
    assert!(!delta.summary_text.contains("parent-turn-2"));
    assert!(!delta.summary_text.contains("fork-aborted"));
}

#[test]
fn side_chat_context_enforces_utf8_8k_cap_and_includes_digest_and_live_pointer() {
    let f = fixture();
    let parent = f.store.thread(&f.thread).unwrap();

    // Old huge multi-byte UTF-8 message exceeding 8,000 chars.
    let huge_utf8 = "🦀日本語テスト".repeat(1_500);
    complete_run(&f.store, &parent.id, "old-prompt", &huge_utf8, &[]);

    // Newest parent activity: message + command + file change.
    let newest_run = complete_run(
        &f.store,
        &parent.id,
        "latest-user-question",
        "newest-parent-digest-marker",
        &[("Bash", "{\"command\":\"cargo check\"}", "finished")],
    );
    f.store
        .record_change(
            &newest_run,
            "crates/orbyn-store/src/lib.rs",
            Snapshot::Stored(b"new".to_vec()),
            true,
            (10, 10_000),
        )
        .unwrap();

    let side = f
        .store
        .create_thread(NewThread {
            project_id: parent.project_id.clone(),
            title: "Side chat".into(),
            engine: parent.engine.clone(),
            model: None,
            cwd: parent.cwd.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("side".into()),
            scratch: false,
        })
        .unwrap();

    let handoff = f
        .store
        .build_side_chat_context(&parent.id, &side.id)
        .unwrap();
    assert_eq!(handoff.strategy, ContextHandoffStrategy::SideChatContext);
    assert_eq!(handoff.thread_id, side.id);
    assert!(
        handoff.summary_text.chars().count() <= SIDE_CHAT_FRAMING_MAX_CHARS,
        "char count {} exceeded {}",
        handoff.summary_text.chars().count(),
        SIDE_CHAT_FRAMING_MAX_CHARS
    );
    assert!(handoff.summary_text.contains(&parent.id));
    assert!(handoff.summary_text.contains("without hijacking"));
    assert!(handoff.summary_text.contains("newest-parent-digest-marker"));
    assert!(handoff.summary_text.contains("cargo check"));
    assert!(
        handoff
            .summary_text
            .contains("crates/orbyn-store/src/lib.rs")
    );
    let expected_pointer = format!(
        "orbyn_thread_read({{ thread_id: \"{}\", view: \"activity\" }})",
        parent.id
    );
    assert!(handoff.summary_text.contains(&expected_pointer));
    assert!(handoff.omitted_count > 0);
    assert!(
        handoff
            .included_items
            .iter()
            .any(|item| item.kind == HistoricalItemKind::FileChange)
    );
}

#[test]
fn fork_lineage_through_seq_before_fork_boundary_never_leaks_post_cutoff_parent_history() {
    let f = fixture();
    let parent = f.thread.clone();
    complete_run(&f.store, &parent, "parent-early", "early-reply", &[]);
    let cutoff = f.store.latest_seq(&parent).unwrap();
    complete_run(&f.store, &parent, "parent-after-cutoff", "late-reply", &[]);

    let fork_through = f.store.latest_seq(&parent).unwrap();
    let parent_thread = f.store.thread(&parent).unwrap();
    let fork = f
        .store
        .fork_thread(
            &parent_thread,
            fork_through,
            "Forked at tip",
            "tester",
            None,
        )
        .unwrap();
    let items = f
        .store
        .read_fork_history_items(&fork.id, Some(cutoff))
        .unwrap();
    let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
    assert!(texts.contains(&"parent-early"));
    assert!(texts.contains(&"early-reply"));
    assert!(!texts.contains(&"parent-after-cutoff"));
    assert!(!texts.contains(&"late-reply"));
}

#[test]
fn pack_handoff_items_oversized_newest_item_omits_older_items_within_budget() {
    let mk = |id: &str, seq: i64, text: &str| HistoricalItem {
        id: id.into(),
        kind: HistoricalItemKind::UserMessage,
        role: Some("user".into()),
        thread_id: "t1".into(),
        run_id: None,
        seq,
        ts: "2026-01-01T00:00:00Z".into(),
        text: text.into(),
        status: None,
        truncated: false,
    };
    let items = vec![
        mk("older-small", 1, "keep-me-out"),
        mk("newest-huge", 2, &"x".repeat(120)),
    ];
    let (summary, included, omitted, omitted_count) = pack_handoff_items(items, 40);
    assert!(
        summary.chars().count() <= 40,
        "summary len {} exceeded budget 40: {summary}",
        summary.chars().count()
    );
    assert_eq!(included.len(), 1);
    assert_eq!(included[0].id, "newest-huge");
    assert!(included[0].truncated);
    assert_eq!(omitted, vec!["older-small".to_string()]);
    assert_eq!(omitted_count, 1);
}
