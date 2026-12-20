//! Open tool-call detection outside a bounded event tail.

use std::collections::HashSet;

use crate::Store;
use crate::error::Result;

impl Store {
    /// Whether any tool call on `thread_id` started without a later end or result in the latest
    /// run. Only tool-call events after the newest `RUN_STARTED` are read (the whole thread when
    /// no run start was recorded), newest first, so neither a long run's tail nor a reused child
    /// thread's old unmatched start can clip or extend the exemption. The query stops at the
    /// first unmatched start; a read error is reported to the caller.
    pub fn thread_has_open_tool_call(&self, thread_id: &str) -> Result<bool> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT event FROM thread_events
             WHERE thread_id = ?1 AND json_valid(event)
               AND json_extract(event, '$.type') IN
                   ('TOOL_CALL_START', 'TOOL_CALL_END', 'TOOL_CALL_RESULT')
               AND seq > COALESCE((
                   SELECT MAX(seq) FROM thread_events
                   WHERE thread_id = ?1 AND json_valid(event)
                     AND json_extract(event, '$.type') = 'RUN_STARTED'
               ), 0)
             ORDER BY seq DESC",
        )?;
        let rows = statement.query_map([thread_id], |row| row.get::<_, String>(0))?;
        let mut closed: HashSet<String> = HashSet::new();
        for row in rows {
            let raw = row?;
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
                continue;
            };
            let Some(id) = value.get("toolCallId").and_then(|id| id.as_str()) else {
                continue;
            };
            match value.get("type").and_then(|kind| kind.as_str()) {
                Some("TOOL_CALL_END" | "TOOL_CALL_RESULT") => {
                    closed.insert(id.to_owned());
                }
                Some("TOOL_CALL_START") if !closed.contains(id) => return Ok(true),
                _ => {}
            }
        }
        Ok(false)
    }
}
