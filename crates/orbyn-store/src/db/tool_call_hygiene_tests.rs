//! Unit tests for `Store::preview_tool_call_hygiene` and `Store::prune_old_tool_calls`.

use orbyn_contracts::AgUiEvent;
use rusqlite::params;

use crate::error::CoreError;
use crate::testing::TempDir;
use crate::{MAX_TOOL_CALL_RETENTION_DAYS, NewProject, NewThread, Store};

const NOW_ISO: &str = "2026-06-15T12:00:00Z";
const OLD_ISO: &str = "2026-04-01T12:00:00Z"; // > 30 days old
const RECENT_ISO: &str = "2026-06-10T12:00:00Z"; // < 30 days old

struct Harness {
    store: Store,
    settled_thread: String,
    active_thread: String,
    settled_run: String,
    _dir: TempDir,
}

fn setup() -> Harness {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    let store = Store::open(&path, "epoch-hygiene").unwrap();
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let mk_thread = |title: &str| {
        store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: title.into(),
                engine: "fake".into(),
                model: None,
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
            .id
    };
    let settled_thread = mk_thread("settled");
    let active_thread = mk_thread("active");
    let settled_run = "run-settled".to_owned();

    // Insert a completed run on settled_thread and a running run on active_thread.
    let conn = store.writer();
    conn.execute(
        "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at)
         VALUES (?1, ?2, 'fake', 'completed', 'epoch-hygiene', ?3, ?3)",
        params![settled_run, settled_thread, OLD_ISO],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at)
         VALUES ('run-active', ?1, 'fake', 'running', 'epoch-hygiene', ?2)",
        params![active_thread, OLD_ISO],
    )
    .unwrap();
    // Insert a durable harness step receipt on the settled run to confirm receipts are never pruned.
    conn.execute(
        "INSERT INTO harness_step_receipts (
            run_id, step_index, call_id, tool_name, request_digest,
            capability_version, state, created_at, updated_at
         ) VALUES (?1, 0, 'call-1', 'read_file', 'sha256:abc', 1, 'completed', 100, 100)",
        params![settled_run],
    )
    .unwrap();
    drop(conn);

    Harness {
        store,
        settled_thread,
        active_thread,
        settled_run,
        _dir: dir,
    }
}

fn insert_event(store: &Store, thread_id: &str, seq: i64, ts: &str, event: &AgUiEvent) -> u64 {
    let raw = serde_json::to_string(event).unwrap();
    let bytes = raw.len() as u64;
    store
        .writer()
        .execute(
            "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
             VALUES (?1, ?2, NULL, ?3, ?4)",
            params![thread_id, seq, ts, raw],
        )
        .unwrap();
    bytes
}

fn insert_item(
    store: &Store,
    thread_id: &str,
    item_id: &str,
    kind: &str,
    raw: &str,
    updated_at: &str,
) -> u64 {
    let bytes = raw.len() as u64;
    store
        .writer()
        .execute(
            "INSERT INTO thread_items (thread_id, item_id, run_id, kind, raw, exit_code, updated_at)
             VALUES (?1, ?2, NULL, ?3, ?4, NULL, ?5)",
            params![thread_id, item_id, kind, raw, updated_at],
        )
        .unwrap();
    bytes
}

fn count_rows(store: &Store, table: &str, thread_id: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE thread_id = ?1");
    store
        .reader()
        .query_row(&sql, [thread_id], |row| row.get(0))
        .unwrap()
}

fn seed_mixed_fixture(h: &Harness) -> (u64, u64) {
    // Settled thread: 2 eligible old tool events, 2 preserved non-tool/marker old events, 1 recent tool event.
    let old_args_bytes = insert_event(
        &h.store,
        &h.settled_thread,
        1,
        OLD_ISO,
        &AgUiEvent::ToolCallArgs {
            tool_call_id: "tc-old".into(),
            delta: "{\"path\":\"/repo/big.txt\"}".into(),
        },
    );
    let old_result_bytes = insert_event(
        &h.store,
        &h.settled_thread,
        2,
        OLD_ISO,
        &AgUiEvent::ToolCallResult {
            message_id: "m-old".into(),
            tool_call_id: "tc-old".into(),
            content: "x".repeat(256),
            role: None,
        },
    );
    insert_event(
        &h.store,
        &h.settled_thread,
        3,
        OLD_ISO,
        &AgUiEvent::ToolCallStart {
            tool_call_id: "tc-old".into(),
            tool_call_name: "read_file".into(),
        },
    );
    insert_event(
        &h.store,
        &h.settled_thread,
        4,
        OLD_ISO,
        &AgUiEvent::ToolCallEnd {
            tool_call_id: "tc-old".into(),
        },
    );
    insert_event(
        &h.store,
        &h.settled_thread,
        5,
        OLD_ISO,
        &AgUiEvent::TextMessageContent {
            message_id: "m-text".into(),
            delta: "keep me".into(),
        },
    );
    let recent_result_bytes = insert_event(
        &h.store,
        &h.settled_thread,
        6,
        RECENT_ISO,
        &AgUiEvent::ToolCallResult {
            message_id: "m-recent".into(),
            tool_call_id: "tc-recent".into(),
            content: "recent output".into(),
            role: None,
        },
    );

    // Settled thread items: 1 eligible old tool_call, 1 preserved non-tool old item, 1 recent tool_call.
    let old_item_bytes = insert_item(
        &h.store,
        &h.settled_thread,
        "item-old-tool",
        "tool_call",
        r#"{"tool":"read_file","output":"old payload"}"#,
        OLD_ISO,
    );
    insert_item(
        &h.store,
        &h.settled_thread,
        "item-old-plan",
        "plan",
        r#"{"summary":"keep plan"}"#,
        OLD_ISO,
    );
    let recent_item_bytes = insert_item(
        &h.store,
        &h.settled_thread,
        "item-recent-tool",
        "tool_call",
        r#"{"tool":"read_file","output":"recent payload"}"#,
        RECENT_ISO,
    );

    // Active thread: 1 old tool event + 1 old tool item that MUST be protected.
    let active_event_bytes = insert_event(
        &h.store,
        &h.active_thread,
        1,
        OLD_ISO,
        &AgUiEvent::ToolCallArgs {
            tool_call_id: "tc-active".into(),
            delta: "{\"active\":true}".into(),
        },
    );
    let active_item_bytes = insert_item(
        &h.store,
        &h.active_thread,
        "item-active-tool",
        "tool_call",
        r#"{"tool":"bash","output":"still running"}"#,
        OLD_ISO,
    );

    let reclaimable = old_args_bytes + old_result_bytes + old_item_bytes;
    let total = reclaimable
        + recent_result_bytes
        + recent_item_bytes
        + active_event_bytes
        + active_item_bytes;
    (reclaimable, total)
}

#[test]
fn preview_reports_exact_counts_and_bytes_without_deleting() {
    let h = setup();
    let (expected_reclaimable, expected_total) = seed_mixed_fixture(&h);

    let report = h.store.preview_tool_call_hygiene(30, NOW_ISO).unwrap();
    assert!(report.dry_run);
    assert_eq!(report.retention_days, 30);
    assert_eq!(report.candidate_events, 2);
    assert_eq!(report.candidate_items, 1);
    assert_eq!(report.reclaimable_bytes, expected_reclaimable);
    assert_eq!(report.total_tool_payload_bytes, expected_total);
    assert_eq!(report.protected_active_threads, 1);
    assert_eq!(report.deleted_events, 0);
    assert_eq!(report.deleted_items, 0);

    // Preview must never delete any rows.
    assert_eq!(count_rows(&h.store, "thread_events", &h.settled_thread), 6);
    assert_eq!(count_rows(&h.store, "thread_items", &h.settled_thread), 3);
    assert_eq!(count_rows(&h.store, "thread_events", &h.active_thread), 1);
    assert_eq!(count_rows(&h.store, "thread_items", &h.active_thread), 1);
}

#[test]
fn prune_deletes_only_eligible_old_settled_rows_and_preserves_active_recent_and_receipts() {
    let h = setup();
    let (expected_reclaimable, expected_total) = seed_mixed_fixture(&h);

    let report = h.store.prune_old_tool_calls(30, NOW_ISO).unwrap();
    assert!(!report.dry_run);
    assert_eq!(report.retention_days, 30);
    assert_eq!(report.candidate_events, 2);
    assert_eq!(report.candidate_items, 1);
    assert_eq!(report.deleted_events, 2);
    assert_eq!(report.deleted_items, 1);
    assert_eq!(report.reclaimable_bytes, expected_reclaimable);
    assert_eq!(report.total_tool_payload_bytes, expected_total);
    assert_eq!(report.protected_active_threads, 1);

    // Settled thread keeps ToolCallStart, ToolCallEnd, TextMessageContent, and recent ToolCallResult (4 events),
    // plus old plan item and recent tool_call item (2 items).
    assert_eq!(count_rows(&h.store, "thread_events", &h.settled_thread), 4);
    assert_eq!(count_rows(&h.store, "thread_items", &h.settled_thread), 2);

    // Active thread keeps all of its old tool rows untouched.
    assert_eq!(count_rows(&h.store, "thread_events", &h.active_thread), 1);
    assert_eq!(count_rows(&h.store, "thread_items", &h.active_thread), 1);

    // Harness step receipts are completely untouched.
    let receipt_count: i64 = h
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM harness_step_receipts WHERE run_id = ?1",
            [&h.settled_run],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(receipt_count, 1);

    // A follow-up preview sees zero remaining candidates.
    let after = h.store.preview_tool_call_hygiene(30, NOW_ISO).unwrap();
    assert_eq!(after.candidate_events, 0);
    assert_eq!(after.candidate_items, 0);
    assert_eq!(after.reclaimable_bytes, 0);
    assert_eq!(after.protected_active_threads, 1);
}

#[test]
fn invalid_retention_days_and_time_fail_closed() {
    let h = setup();
    assert!(matches!(
        h.store.preview_tool_call_hygiene(0, NOW_ISO),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        h.store.prune_old_tool_calls(0, NOW_ISO),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        h.store
            .preview_tool_call_hygiene(MAX_TOOL_CALL_RETENTION_DAYS + 1, NOW_ISO),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        h.store.preview_tool_call_hygiene(30, "not-a-timestamp"),
        Err(CoreError::Invalid(_))
    ));
}

#[test]
fn malformed_json_event_rows_do_not_break_hygiene() {
    let h = setup();
    h.store
        .writer()
        .execute(
            "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
             VALUES (?1, 1, NULL, ?2, 'not-valid-json')",
            params![h.settled_thread, OLD_ISO],
        )
        .unwrap();

    let preview = h.store.preview_tool_call_hygiene(30, NOW_ISO).unwrap();
    assert_eq!(preview.candidate_events, 0);
    let pruned = h.store.prune_old_tool_calls(30, NOW_ISO).unwrap();
    assert_eq!(pruned.deleted_events, 0);
    assert_eq!(count_rows(&h.store, "thread_events", &h.settled_thread), 1);
}

#[test]
fn prune_preserves_tool_call_result_without_tool_call_end_and_keeps_open_calls_false() {
    let h = setup();

    // Call 1: closed ONLY by ToolCallResult (no ToolCallEnd).
    // Its ToolCallArgs may be pruned, but its ToolCallResult MUST stay so thread_has_open_tool_call stays false.
    insert_event(
        &h.store,
        &h.settled_thread,
        1,
        OLD_ISO,
        &AgUiEvent::ToolCallStart {
            tool_call_id: "tc-no-end".into(),
            tool_call_name: "read_file".into(),
        },
    );
    let no_end_args_bytes = insert_event(
        &h.store,
        &h.settled_thread,
        2,
        OLD_ISO,
        &AgUiEvent::ToolCallArgs {
            tool_call_id: "tc-no-end".into(),
            delta: "{\"path\":\"a\"}".into(),
        },
    );
    insert_event(
        &h.store,
        &h.settled_thread,
        3,
        OLD_ISO,
        &AgUiEvent::ToolCallResult {
            message_id: "m-no-end".into(),
            tool_call_id: "tc-no-end".into(),
            content: "result without end".into(),
            role: None,
        },
    );

    // Call 2: closed by BOTH ToolCallEnd and ToolCallResult.
    // Both ToolCallArgs and ToolCallResult are safely prunable while ToolCallEnd keeps the call closed.
    insert_event(
        &h.store,
        &h.settled_thread,
        4,
        OLD_ISO,
        &AgUiEvent::ToolCallStart {
            tool_call_id: "tc-with-end".into(),
            tool_call_name: "read_file".into(),
        },
    );
    let with_end_args_bytes = insert_event(
        &h.store,
        &h.settled_thread,
        5,
        OLD_ISO,
        &AgUiEvent::ToolCallArgs {
            tool_call_id: "tc-with-end".into(),
            delta: "{\"path\":\"b\"}".into(),
        },
    );
    insert_event(
        &h.store,
        &h.settled_thread,
        6,
        OLD_ISO,
        &AgUiEvent::ToolCallEnd {
            tool_call_id: "tc-with-end".into(),
        },
    );
    let with_end_result_bytes = insert_event(
        &h.store,
        &h.settled_thread,
        7,
        OLD_ISO,
        &AgUiEvent::ToolCallResult {
            message_id: "m-with-end".into(),
            tool_call_id: "tc-with-end".into(),
            content: "result with end".into(),
            role: None,
        },
    );

    assert!(
        !h.store
            .thread_has_open_tool_call(&h.settled_thread)
            .unwrap()
    );

    let preview = h.store.preview_tool_call_hygiene(30, NOW_ISO).unwrap();
    assert_eq!(preview.candidate_events, 3);
    assert_eq!(
        preview.reclaimable_bytes,
        no_end_args_bytes + with_end_args_bytes + with_end_result_bytes
    );

    let pruned = h.store.prune_old_tool_calls(30, NOW_ISO).unwrap();
    assert_eq!(pruned.deleted_events, 3);
    assert_eq!(count_rows(&h.store, "thread_events", &h.settled_thread), 4);
    assert!(
        !h.store
            .thread_has_open_tool_call(&h.settled_thread)
            .unwrap()
    );
}
