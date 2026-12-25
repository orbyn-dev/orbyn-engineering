//! Zero-copy stored thread-event reads backed by `serde_json::value::RawValue`.

use rusqlite::{Row, params};
use serde::Serialize;
use serde_json::value::RawValue;

use crate::{Store, error::Result};

/// A stored thread event whose `event` payload is validated in place as a [`RawValue`]
/// rather than deserialized into `AgUiEvent`. Field names, order, and nullability match
/// `orbyn_contracts::ThreadEvent` for identical JSON wire output.
#[derive(Debug, Clone, Serialize)]
pub struct RawThreadEvent {
    pub seq: i64,
    pub thread_id: String,
    pub run_id: Option<String>,
    pub ts: String,
    pub event: Box<RawValue>,
}

fn raw_event_row(row: &Row<'_>) -> rusqlite::Result<RawThreadEvent> {
    let event = RawValue::from_string(row.get::<_, String>(4)?).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(RawThreadEvent {
        thread_id: row.get(0)?,
        seq: row.get(1)?,
        run_id: row.get(2)?,
        ts: row.get(3)?,
        event,
    })
}

impl Store {
    /// Events after `after` in `seq` order, keeping each stored JSON payload
    /// as a validated [`RawValue`] without `AgUiEvent` deserialization.
    pub fn events_after_raw(
        &self,
        id: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<RawThreadEvent>> {
        let conn = self.reader();
        let sql = "SELECT thread_id, seq, run_id, ts, event FROM thread_events
                   WHERE thread_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3";
        let mut stmt = conn.prepare_cached(sql)?;
        let rows = stmt.query_map(params![id, after, limit], raw_event_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{admit, fixture};
    use orbyn_contracts::AgUiEvent;
    use rusqlite::params;
    use serde::Serialize;
    use serde_json::{Value, json};

    fn enc(v: &impl Serialize) -> String {
        serde_json::to_string(v).unwrap()
    }

    #[test]
    fn events_after_raw_matches_typed_wire_json_across_event_variants() {
        let f = fixture();
        let run = admit(&f.store, &f.thread).unwrap().id;
        let payload = json!([
            {"type": "TEXT_MESSAGE_START", "messageId": "m1", "role": "assistant"},
            {"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": "Line \"q\" \\p\n日本語 🚀 \t\u{0008}"},
            {"type": "TOOL_CALL_START", "toolCallId": "tc1", "toolCallName": "shell"},
            {"type": "TOOL_CALL_ARGS", "toolCallId": "tc1", "delta": "{\"cmd\":\"echo \\\"hi\\\"\",\"a\":[1,null]}"},
            {"type": "TOOL_CALL_RESULT", "messageId": "r1", "toolCallId": "tc1", "content": "ok\nline2"},
            {"type": "CUSTOM", "name": "usage", "value": {"total": 420, "cached": null, "nested": {"x": [1, "two"]}}},
            {"type": "RUN_FINISHED", "threadId": f.thread, "runId": run, "outcome": {"type": "success"}}
        ]);
        let evs: Vec<AgUiEvent> = serde_json::from_value(payload).unwrap();
        f.store.append_run_events(&run, &evs).unwrap();
        let note = json!({"type": "CUSTOM", "name": "n", "value": {"k": null}});
        let note: AgUiEvent = serde_json::from_value(note).unwrap();
        f.store.append_thread_event(&f.thread, &note).unwrap();

        let typed = f.store.events_after(&f.thread, 0, 100).unwrap();
        let raw = f.store.events_after_raw(&f.thread, 0, 100).unwrap();
        assert_eq!(raw.len(), typed.len());
        assert!(raw.iter().any(|e| e.run_id.is_none()) && raw.iter().any(|e| e.run_id.is_some()));
        for (r, t) in raw.iter().zip(&typed) {
            let (rj, tj) = (enc(r), enc(t));
            assert_eq!(rj, tj);
            assert_eq!(
                serde_json::from_str::<Value>(&rj).unwrap(),
                serde_json::to_value(t).unwrap()
            );
        }
    }

    #[test]
    fn events_after_raw_cursor_and_batch_ordering_match_events_after() {
        let f = fixture();
        let run = admit(&f.store, &f.thread).unwrap().id;
        let evs: Vec<AgUiEvent> = (0..15)
            .map(|i| serde_json::from_value(json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m", "delta": format!("c{i}")})).unwrap())
            .collect();
        f.store.append_run_events(&run, &evs).unwrap();

        let (mut cursor, mut total) = (0, 0);
        loop {
            let raw = f.store.events_after_raw(&f.thread, cursor, 4).unwrap();
            let typed = f.store.events_after(&f.thread, cursor, 4).unwrap();
            assert_eq!(raw.len(), typed.len());
            if raw.is_empty() {
                break;
            }
            for (r, t) in raw.iter().zip(&typed) {
                assert_eq!(enc(r), enc(t));
            }
            cursor = raw.last().unwrap().seq;
            total += raw.len();
        }
        assert_eq!(
            total,
            f.store.events_after(&f.thread, 0, 100).unwrap().len()
        );
        let at_end = f.store.events_after_raw(&f.thread, cursor, 4).unwrap();
        let zero = f.store.events_after_raw(&f.thread, 0, 0).unwrap();
        assert!(at_end.is_empty() && zero.is_empty());
    }

    #[test]
    fn events_after_raw_rejects_malformed_json_without_panicking() {
        let truncated = String::from_utf8(vec![b'{', b'"', b'a']).unwrap();
        let sql = "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
                   VALUES (?1, ?2, NULL, '2026-12-25T10:00:00Z', ?3)";
        for bad in [truncated.as_str(), "", r#"{"ok":true} trailing"#] {
            let f = fixture();
            let seq = f.store.latest_seq(&f.thread).unwrap() + 1;
            let conn = f.store.writer();
            conn.execute(sql, params![f.thread, seq, bad]).unwrap();
            drop(conn);
            assert!(f.store.events_after_raw(&f.thread, 0, 10).is_err());
            assert!(f.store.events_after(&f.thread, 0, 10).is_err());
        }
    }
}
