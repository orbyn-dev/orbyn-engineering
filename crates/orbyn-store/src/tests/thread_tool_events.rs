//! Thread tool-event reads used by the trusted Explain tool-group join.

use orbyn_contracts::AgUiEvent;

use super::fixture;

fn raw_event(store: &crate::Store, thread: &str, raw: &str) {
    let seq: i64 = store
        .writer()
        .query_row(
            "SELECT next_seq FROM threads WHERE id = ?1",
            [thread],
            |row| row.get(0),
        )
        .unwrap();
    store
        .writer()
        .execute(
            "INSERT INTO thread_events (thread_id, seq, run_id, ts, event) VALUES (?1, ?2, NULL, 'now', ?3)",
            rusqlite::params![thread, seq, raw],
        )
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE threads SET next_seq = next_seq + 1 WHERE id = ?1",
            [thread],
        )
        .unwrap();
}

#[test]
fn malformed_tool_event_rows_are_skipped_and_valid_ones_kept() {
    let f = fixture();
    raw_event(&f.store, &f.thread, "not json at all");
    raw_event(&f.store, &f.thread, r#"{"type":"TOOL_CALL_START"}"#);
    f.store
        .append_thread_event(
            &f.thread,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-1".into(),
                tool_call_name: "orbyn_code_run".into(),
            },
        )
        .unwrap();
    raw_event(&f.store, &f.thread, r#"{"type":"NOT_A_TOOL_EVENT"}"#);
    f.store
        .append_thread_event(
            &f.thread,
            &AgUiEvent::ToolCallResult {
                message_id: "m-1".into(),
                tool_call_id: "tc-1".into(),
                content: "{}".into(),
                role: None,
            },
        )
        .unwrap();

    let events = f.store.thread_tool_events(&f.thread, 2_000).unwrap();
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(matches!(
        &events[0].event,
        AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id == "tc-1"
    ));
    assert!(matches!(
        &events[1].event,
        AgUiEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "tc-1"
    ));
    assert!(
        f.store
            .thread_tool_events("missing", 2_000)
            .unwrap()
            .is_empty()
    );
}
