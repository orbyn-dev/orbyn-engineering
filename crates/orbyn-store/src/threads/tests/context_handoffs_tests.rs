//! Migration 160, structured handoff ledger, session watermarks, and effective handoff event tests.

use orbyn_contracts::{
    AgUiEvent, ContextHandoff, ContextHandoffStrategy, HandoffStatus, HistoricalItem,
    HistoricalItemKind, ModelSelection, ProviderThreadSessionWatermark, RunState,
};
use rusqlite::Connection;

use crate::migrations;
use crate::testing::TempDir;
use crate::tests::{admit, fixture};
use crate::{AuditRecord, Store};

fn database_at(dir: &TempDir, through: i64) -> (std::path::PathBuf, Connection) {
    let path = dir.path().join("legacy-159.sqlite3");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= through)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    (path, conn)
}

pub(super) fn sample_handoff(id: &str, thread_id: &str, created_at: &str) -> ContextHandoff {
    ContextHandoff {
        id: id.to_owned(),
        thread_id: thread_id.to_owned(),
        source_engine: Some("claude".into()),
        target_engine: Some("codex".into()),
        strategy: ContextHandoffStrategy::DeltaSinceTargetLastSeen,
        status: HandoffStatus::Ready,
        through_seq: 12,
        summary_text: "Implemented migration 160".into(),
        included_items: vec![HistoricalItem {
            id: "item-1".into(),
            kind: HistoricalItemKind::AssistantMessage,
            role: Some("assistant".into()),
            thread_id: thread_id.to_owned(),
            run_id: Some("run-1".into()),
            seq: 11,
            ts: "2026-12-21T00:00:01Z".into(),
            text: "Done".into(),
            status: Some("completed".into()),
            truncated: false,
        }],
        omitted_item_ids: vec!["item-0".into()],
        omitted_count: 1,
        estimated_tokens: 420,
        token_budget: 4000,
        created_at: created_at.to_owned(),
        consumed_at: None,
        consumed_by_run_id: None,
    }
}

fn append_text_turn(store: &Store, run_id: &str, message_id: &str, role: &str, text: &str) {
    store
        .append_run_event(
            run_id,
            &AgUiEvent::TextMessageStart {
                message_id: message_id.to_owned(),
                role: role.to_owned(),
            },
        )
        .unwrap();
    store
        .append_run_event(
            run_id,
            &AgUiEvent::TextMessageContent {
                message_id: message_id.to_owned(),
                delta: text.to_owned(),
            },
        )
        .unwrap();
}

fn append_custom(store: &Store, thread_id: &str, name: &str, value: serde_json::Value) -> i64 {
    store
        .commit(|tx, appended| {
            let record = crate::insert_event(
                tx,
                appended,
                thread_id,
                None,
                &AgUiEvent::Custom {
                    name: name.to_owned(),
                    value,
                },
            )?;
            Ok(record.seq)
        })
        .unwrap()
}

#[test]
fn migration_160_creates_tables_on_fresh_and_upgraded_databases() {
    let f = fixture();
    let conn = f.store.reader();
    for table in ["context_handoffs", "provider_thread_sessions"] {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert!(exists, "{table} should exist on fresh db");
    }
    let idx_exists: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_context_handoffs_thread_status')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(idx_exists);
    drop(conn);

    // Upgrade from migration 159 preserves threads and enables cascade-deleted handoffs/watermarks.
    let dir = TempDir::new();
    let (path, legacy) = database_at(&dir, 159);
    legacy
        .execute_batch(
            "INSERT INTO projects (id, name, path, trusted, is_git, created_at)
             VALUES ('p1', 'p', '/tmp/p1', 1, 1, '2026-12-21T00:00:00Z');
             INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
             VALUES ('t1', 'p1', 'thread', 'claude', '/tmp/p1', '2026-12-21T00:00:00Z', '2026-12-21T00:00:00Z');",
        )
        .unwrap();
    drop(legacy);

    let upgraded = Store::open(&path, "epoch-upgrade").unwrap();
    let upgrade = upgraded.upgrade().expect("upgrade from 159");
    assert_eq!(upgrade.from, 159);
    assert_eq!(upgrade.to, migrations::MIGRATIONS.last().unwrap().0);

    let handoff = sample_handoff("h-up", "t1", "2026-12-21T00:00:02Z");
    upgraded.create_context_handoff(&handoff).unwrap();
    assert_eq!(
        upgraded.latest_ready_context_handoff("t1").unwrap(),
        Some(handoff)
    );
    upgraded
        .upsert_provider_session_watermark(&ProviderThreadSessionWatermark {
            thread_id: "t1".into(),
            engine: "claude".into(),
            engine_session: Some("sess-1".into()),
            last_seen_run_ordinal: 1,
            last_seen_seq: 12,
            last_used_tokens: Some(100),
            last_max_tokens: Some(200_000),
            auto_compact_threshold: None,
            updated_at: "2026-12-21T00:00:03Z".into(),
        })
        .unwrap();

    upgraded.delete_thread("t1", "tester").unwrap();
    assert!(upgraded.get_context_handoff("h-up").unwrap().is_none());
    assert!(
        upgraded
            .provider_session_watermark("t1", "claude")
            .unwrap()
            .is_none()
    );
}

#[test]
fn context_handoff_ledger_round_trip_supersede_and_consume() {
    let f = fixture();
    assert_eq!(
        f.store.latest_ready_context_handoff(&f.thread).unwrap(),
        None
    );
    assert_eq!(f.store.get_context_handoff("missing").unwrap(), None);
    assert_eq!(f.store.list_context_handoffs(&f.thread).unwrap(), vec![]);

    let h1 = sample_handoff("h-1", &f.thread, "2026-12-21T00:00:01Z");
    f.store.create_context_handoff(&h1).unwrap();
    assert_eq!(
        f.store.get_context_handoff("h-1").unwrap().as_ref(),
        Some(&h1)
    );
    assert_eq!(
        f.store
            .latest_ready_context_handoff(&f.thread)
            .unwrap()
            .as_ref(),
        Some(&h1)
    );

    // Second create atomically supersedes the previous ready handoff.
    let mut h2 = sample_handoff("h-2", &f.thread, "2026-12-21T00:00:02Z");
    h2.strategy = ContextHandoffStrategy::OverflowRotation;
    h2.source_engine = Some("codex".into());
    h2.target_engine = None;
    f.store.create_context_handoff(&h2).unwrap();

    let h1_after = f.store.get_context_handoff("h-1").unwrap().unwrap();
    assert_eq!(h1_after.status, HandoffStatus::Superseded);
    assert_eq!(
        f.store
            .latest_ready_context_handoff(&f.thread)
            .unwrap()
            .as_ref(),
        Some(&h2)
    );
    let listed = f.store.list_context_handoffs(&f.thread).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, "h-2");
    assert_eq!(listed[1].id, "h-1");

    // Consuming transitions ready -> consumed once.
    assert!(f.store.consume_context_handoff("h-2", "run-abc").unwrap());
    assert!(!f.store.consume_context_handoff("h-2", "run-other").unwrap());
    assert!(!f.store.consume_context_handoff("h-1", "run-other").unwrap());
    assert!(
        !f.store
            .consume_context_handoff("missing", "run-other")
            .unwrap()
    );

    let h2_after = f.store.get_context_handoff("h-2").unwrap().unwrap();
    assert_eq!(h2_after.status, HandoffStatus::Consumed);
    assert!(h2_after.consumed_at.is_some());
    assert_eq!(h2_after.consumed_by_run_id.as_deref(), Some("run-abc"));
    assert_eq!(
        f.store.latest_ready_context_handoff(&f.thread).unwrap(),
        None
    );

    // Explicit supersede_ready_context_handoffs supersedes any ready handoffs.
    let h3 = sample_handoff("h-3", &f.thread, "2026-12-21T00:00:03Z");
    f.store.create_context_handoff(&h3).unwrap();
    assert_eq!(
        f.store.supersede_ready_context_handoffs(&f.thread).unwrap(),
        1
    );
    assert_eq!(
        f.store.supersede_ready_context_handoffs(&f.thread).unwrap(),
        0
    );
    assert_eq!(
        f.store.get_context_handoff("h-3").unwrap().unwrap().status,
        HandoffStatus::Superseded
    );
}

#[test]
fn clear_handoff_for_run_consumes_ready_context_handoffs_only_on_completion() {
    let f = fixture();
    let h1 = sample_handoff("h-cancel", &f.thread, "2026-12-21T00:00:01Z");
    f.store.create_context_handoff(&h1).unwrap();
    f.store.set_handoff(&f.thread, "legacy handoff").unwrap();

    // Cancelled and failed runs preserve both legacy and structured handoffs.
    let r_cancel = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r_cancel.id).unwrap();
    f.store.mark_running(&r_cancel.id).unwrap();
    f.store
        .finish_run(&r_cancel.id, RunState::Cancelled, None)
        .unwrap();
    assert_eq!(
        f.store
            .latest_ready_context_handoff(&f.thread)
            .unwrap()
            .as_ref(),
        Some(&h1)
    );
    assert_eq!(
        f.store.pending_handoff(&f.thread).unwrap().as_deref(),
        Some("legacy handoff")
    );

    let r_fail = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r_fail.id).unwrap();
    f.store.mark_running(&r_fail.id).unwrap();
    f.store
        .finish_run(&r_fail.id, RunState::Failed, Some("boom"))
        .unwrap();
    assert_eq!(
        f.store
            .latest_ready_context_handoff(&f.thread)
            .unwrap()
            .as_ref(),
        Some(&h1)
    );

    // Completed run consumes ready handoff and records run_id + consumed_at.
    let r_done = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r_done.id).unwrap();
    f.store.mark_running(&r_done.id).unwrap();
    f.store
        .finish_run(&r_done.id, RunState::Completed, None)
        .unwrap();

    assert_eq!(f.store.pending_handoff(&f.thread).unwrap(), None);
    assert_eq!(
        f.store.latest_ready_context_handoff(&f.thread).unwrap(),
        None
    );
    let consumed = f.store.get_context_handoff("h-cancel").unwrap().unwrap();
    assert_eq!(consumed.status, HandoffStatus::Consumed);
    assert_eq!(
        consumed.consumed_by_run_id.as_deref(),
        Some(r_done.id.as_str())
    );
    assert!(consumed.consumed_at.is_some());

    // If the thread switched engines while an old-engine run completes, neither is cleared.
    let r_old = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r_old.id).unwrap();
    f.store.mark_running(&r_old.id).unwrap();
    let h_new = sample_handoff("h-switched", &f.thread, "2026-12-21T00:00:02Z");
    f.store.create_context_handoff(&h_new).unwrap();
    f.store
        .switch_thread_engine(&f.thread, "codex", &ModelSelection::default(), "switched")
        .unwrap();
    f.store
        .finish_run(&r_old.id, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store
            .latest_ready_context_handoff(&f.thread)
            .unwrap()
            .as_ref(),
        Some(&h_new)
    );
}

#[test]
fn provider_session_watermarks_round_trip_and_upsert() {
    let f = fixture();
    assert_eq!(
        f.store
            .provider_session_watermark(&f.thread, "claude")
            .unwrap(),
        None
    );
    assert_eq!(
        f.store.list_provider_session_watermarks(&f.thread).unwrap(),
        vec![]
    );

    let wm_claude = ProviderThreadSessionWatermark {
        thread_id: f.thread.clone(),
        engine: "claude".into(),
        engine_session: Some("sess-c1".into()),
        last_seen_run_ordinal: 2,
        last_seen_seq: 18,
        last_used_tokens: Some(12_500),
        last_max_tokens: Some(200_000),
        auto_compact_threshold: Some(160_000),
        updated_at: "2026-12-21T00:00:01Z".into(),
    };
    let wm_codex = ProviderThreadSessionWatermark {
        thread_id: f.thread.clone(),
        engine: "codex".into(),
        engine_session: None,
        last_seen_run_ordinal: 1,
        last_seen_seq: 8,
        last_used_tokens: None,
        last_max_tokens: None,
        auto_compact_threshold: None,
        updated_at: "2026-12-21T00:00:02Z".into(),
    };
    f.store
        .upsert_provider_session_watermark(&wm_claude)
        .unwrap();
    f.store
        .upsert_provider_session_watermark(&wm_codex)
        .unwrap();

    assert_eq!(
        f.store
            .provider_session_watermark(&f.thread, "claude")
            .unwrap(),
        Some(wm_claude.clone())
    );
    assert_eq!(
        f.store
            .provider_session_watermark(&f.thread, "codex")
            .unwrap(),
        Some(wm_codex.clone())
    );

    let list = f.store.list_provider_session_watermarks(&f.thread).unwrap();
    assert_eq!(list, vec![wm_codex.clone(), wm_claude.clone()]);

    // Upsert updates existing (thread_id, engine) row in place.
    let wm_claude_v2 = ProviderThreadSessionWatermark {
        engine_session: Some("sess-c2".into()),
        last_seen_run_ordinal: 3,
        last_seen_seq: 30,
        last_used_tokens: Some(45_000),
        updated_at: "2026-12-21T00:00:05Z".into(),
        ..wm_claude
    };
    f.store
        .upsert_provider_session_watermark(&wm_claude_v2)
        .unwrap();
    assert_eq!(
        f.store
            .provider_session_watermark(&f.thread, "claude")
            .unwrap(),
        Some(wm_claude_v2.clone())
    );
    assert_eq!(
        f.store.list_provider_session_watermarks(&f.thread).unwrap(),
        vec![wm_claude_v2, wm_codex]
    );
}

#[test]
fn effective_handoff_events_and_handoff_text_filter_clear_rewind_and_cancelled_runs() {
    let f = fixture();

    // Run 1: kept initially, then cleared.
    let r1 = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r1.id).unwrap();
    f.store.mark_running(&r1.id).unwrap();
    append_text_turn(&f.store, &r1.id, "m1", "assistant", "before-clear");
    f.store
        .finish_run(&r1.id, RunState::Completed, None)
        .unwrap();

    let seq_before_clear = f.store.latest_seq(&f.thread).unwrap();
    // Before clear boundary, handoff_text sees run 1.
    assert!(
        f.store
            .handoff_text(&f.thread, seq_before_clear)
            .unwrap()
            .contains("before-clear")
    );

    let clear_seq = append_custom(&f.store, &f.thread, "thread.cleared", serde_json::json!({}));

    // Run 2: after clear, kept.
    let r2 = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r2.id).unwrap();
    f.store.mark_running(&r2.id).unwrap();
    append_text_turn(&f.store, &r2.id, "m2", "assistant", "kept-after-clear");
    f.store
        .finish_run(&r2.id, RunState::Completed, None)
        .unwrap();
    let keep_through = f.store.latest_seq(&f.thread).unwrap();

    // Run 3: rewound past via record_rewind.
    let r3 = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r3.id).unwrap();
    f.store.mark_running(&r3.id).unwrap();
    append_text_turn(&f.store, &r3.id, "m3", "assistant", "rewound-away");
    f.store
        .finish_run(&r3.id, RunState::Completed, None)
        .unwrap();

    for engine in ["codex", "claude"] {
        f.store
            .upsert_provider_session_watermark(&ProviderThreadSessionWatermark {
                thread_id: f.thread.clone(),
                engine: engine.into(),
                engine_session: Some(format!("{engine}-discarded")),
                last_seen_run_ordinal: 3,
                last_seen_seq: keep_through + 1,
                last_used_tokens: None,
                last_max_tokens: None,
                auto_compact_threshold: None,
                updated_at: "2026-12-21T00:00:05Z".into(),
            })
            .unwrap();
    }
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
                run_id: Some(r3.id.clone()),
                detail: serde_json::json!({}),
            },
            false,
        )
        .unwrap();

    assert!(
        f.store
            .list_provider_session_watermarks(&f.thread)
            .unwrap()
            .is_empty()
    );

    // Run 4: cancelled run -> excluded automatically.
    let r4 = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r4.id).unwrap();
    f.store.mark_running(&r4.id).unwrap();
    append_text_turn(&f.store, &r4.id, "m4", "assistant", "cancelled-turn");
    f.store
        .finish_run(&r4.id, RunState::Cancelled, None)
        .unwrap();

    // Run 5: completed, and another run 6 we exclude explicitly.
    let r5 = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r5.id).unwrap();
    f.store.mark_running(&r5.id).unwrap();
    append_text_turn(&f.store, &r5.id, "m5", "assistant", "final-kept");
    f.store
        .finish_run(&r5.id, RunState::Completed, None)
        .unwrap();

    let r6 = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&r6.id).unwrap();
    f.store.mark_running(&r6.id).unwrap();
    append_text_turn(&f.store, &r6.id, "m6", "assistant", "explicitly-excluded");
    f.store
        .finish_run(&r6.id, RunState::Completed, None)
        .unwrap();

    let latest = f.store.latest_seq(&f.thread).unwrap();
    let effective = f
        .store
        .effective_handoff_events(&f.thread, latest, std::slice::from_ref(&r6.id))
        .unwrap();
    assert!(effective.iter().all(|ev| ev.seq > clear_seq));
    assert!(
        effective
            .iter()
            .all(|ev| ev.run_id.as_deref() != Some(r3.id.as_str()))
    );
    assert!(
        effective
            .iter()
            .all(|ev| ev.run_id.as_deref() != Some(r4.id.as_str()))
    );
    assert!(
        effective
            .iter()
            .all(|ev| ev.run_id.as_deref() != Some(r6.id.as_str()))
    );

    let handoff = f
        .store
        .handoff_excluding_runs(&f.thread, latest, std::slice::from_ref(&r6.id))
        .unwrap();
    assert!(!handoff.contains("before-clear"));
    assert!(handoff.contains("kept-after-clear"));
    assert!(!handoff.contains("rewound-away"));
    assert!(!handoff.contains("cancelled-turn"));
    assert!(handoff.contains("final-kept"));
    assert!(!handoff.contains("explicitly-excluded"));

    let recovery = f.store.recovery_handoff(&f.thread).unwrap();
    assert!(!recovery.contains("before-clear"));
    assert!(!recovery.contains("rewound-away"));
    assert!(!recovery.contains("cancelled-turn"));
    assert!(recovery.contains("kept-after-clear"));
    assert!(recovery.contains("final-kept"));
    assert!(recovery.contains("explicitly-excluded"));

    // A later clear empties earlier turns up to that clear boundary.
    let second_clear = append_custom(&f.store, &f.thread, "thread.cleared", serde_json::json!({}));
    assert!(
        f.store
            .effective_handoff_events(&f.thread, second_clear, &[])
            .unwrap()
            .is_empty()
    );
    assert_eq!(f.store.recovery_handoff(&f.thread).unwrap(), "");
    // Querying `through` before the second clear still respects only the first clear.
    assert!(
        f.store
            .handoff_text(&f.thread, latest)
            .unwrap()
            .contains("final-kept")
    );
}
