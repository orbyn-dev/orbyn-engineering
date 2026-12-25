//! Storage hygiene for old tool-call payloads in `thread_events` and `thread_items`.
//!
//! Previews and prunes ONLY old `TOOL_CALL_ARGS` / `TOOL_CALL_RESULT` rows in
//! `thread_events` and `tool_call` / `tool_use` / `tool_result` rows in `thread_items`
//! on non-active (settled) threads. Active/running threads, recent rows, non-tool
//! events/items, and all Crew / receipt / checkpoint tables are never touched.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::Store;
use crate::error::{CoreError, Result};
use crate::util::{format_unix, parse_time};

/// Minimum allowed retention window in days (fail-closed).
pub const MIN_TOOL_CALL_RETENTION_DAYS: u32 = 1;
/// Maximum allowed retention window in days (~100 years).
pub const MAX_TOOL_CALL_RETENTION_DAYS: u32 = 36_500;

/// Summary of eligible or pruned old tool-call payload rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallHygieneReport {
    pub retention_days: u32,
    pub candidate_events: u64,
    pub candidate_items: u64,
    pub reclaimable_bytes: u64,
    pub total_tool_payload_bytes: u64,
    pub protected_active_threads: u64,
    pub deleted_events: u64,
    pub deleted_items: u64,
    pub dry_run: bool,
}

const TOTAL_EVENT_BYTES_SQL: &str = "SELECT COALESCE(SUM(LENGTH(CAST(event AS BLOB))), 0)
    FROM thread_events
    WHERE json_valid(event) = 1
      AND json_extract(event, '$.type') IN ('TOOL_CALL_ARGS', 'TOOL_CALL_RESULT')";

const TOTAL_ITEM_BYTES_SQL: &str = "SELECT COALESCE(SUM(LENGTH(CAST(raw AS BLOB))), 0)
    FROM thread_items
    WHERE kind IN ('tool_call', 'tool_use', 'tool_result')";

const CANDIDATE_EVENTS_SQL: &str = "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(e.event AS BLOB))), 0)
    FROM thread_events e
    WHERE e.ts < ?1
      AND json_valid(e.event) = 1
      AND (
          json_extract(e.event, '$.type') = 'TOOL_CALL_ARGS'
          OR (
              json_extract(e.event, '$.type') = 'TOOL_CALL_RESULT'
              AND EXISTS (
                  SELECT 1 FROM thread_events end_ev
                  WHERE end_ev.thread_id = e.thread_id
                    AND end_ev.run_id IS e.run_id
                    AND json_valid(end_ev.event) = 1
                    AND json_extract(end_ev.event, '$.type') = 'TOOL_CALL_END'
                    AND json_extract(end_ev.event, '$.toolCallId') = json_extract(e.event, '$.toolCallId')
              )
          )
      )
      AND NOT EXISTS (
          SELECT 1 FROM runs r
          WHERE r.thread_id = e.thread_id
            AND r.state IN ('admitted', 'starting', 'running', 'awaiting_approval')
      )";

const CANDIDATE_ITEMS_SQL: &str = "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(raw AS BLOB))), 0)
    FROM thread_items
    WHERE updated_at < ?1
      AND kind IN ('tool_call', 'tool_use', 'tool_result')
      AND NOT EXISTS (
          SELECT 1 FROM runs r
          WHERE r.thread_id = thread_items.thread_id
            AND r.state IN ('admitted', 'starting', 'running', 'awaiting_approval')
      )";

const PROTECTED_ACTIVE_THREADS_SQL: &str = "SELECT COUNT(DISTINCT thread_id)
    FROM runs
    WHERE state IN ('admitted', 'starting', 'running', 'awaiting_approval')";

const DELETE_EVENTS_SQL: &str = "DELETE FROM thread_events
    WHERE ts < ?1
      AND json_valid(event) = 1
      AND (
          json_extract(event, '$.type') = 'TOOL_CALL_ARGS'
          OR (
              json_extract(event, '$.type') = 'TOOL_CALL_RESULT'
              AND EXISTS (
                  SELECT 1 FROM thread_events end_ev
                  WHERE end_ev.thread_id = thread_events.thread_id
                    AND end_ev.run_id IS thread_events.run_id
                    AND json_valid(end_ev.event) = 1
                    AND json_extract(end_ev.event, '$.type') = 'TOOL_CALL_END'
                    AND json_extract(end_ev.event, '$.toolCallId') = json_extract(thread_events.event, '$.toolCallId')
              )
          )
      )
      AND NOT EXISTS (
          SELECT 1 FROM runs r
          WHERE r.thread_id = thread_events.thread_id
            AND r.state IN ('admitted', 'starting', 'running', 'awaiting_approval')
      )";

const DELETE_ITEMS_SQL: &str = "DELETE FROM thread_items
    WHERE updated_at < ?1
      AND kind IN ('tool_call', 'tool_use', 'tool_result')
      AND NOT EXISTS (
          SELECT 1 FROM runs r
          WHERE r.thread_id = thread_items.thread_id
            AND r.state IN ('admitted', 'starting', 'running', 'awaiting_approval')
      )";

fn retention_cutoff(retention_days: u32, now_iso: &str) -> Result<String> {
    if !(MIN_TOOL_CALL_RETENTION_DAYS..=MAX_TOOL_CALL_RETENTION_DAYS).contains(&retention_days) {
        return Err(CoreError::Invalid(format!(
            "retention_days must be a whole number from {MIN_TOOL_CALL_RETENTION_DAYS} to {MAX_TOOL_CALL_RETENTION_DAYS}."
        )));
    }
    let now_unix = parse_time(now_iso)
        .ok_or_else(|| CoreError::Invalid("storage hygiene time must be RFC 3339.".into()))?;
    let seconds = i64::from(retention_days).saturating_mul(24 * 60 * 60);
    Ok(format_unix(now_unix.saturating_sub(seconds)))
}

struct HygieneSnapshot {
    candidate_events: u64,
    candidate_items: u64,
    reclaimable_bytes: u64,
    total_tool_payload_bytes: u64,
    protected_active_threads: u64,
}

fn non_negative_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn query_snapshot(conn: &Connection, cutoff: &str) -> Result<HygieneSnapshot> {
    let total_event_bytes: i64 = conn.query_row(TOTAL_EVENT_BYTES_SQL, [], |row| row.get(0))?;
    let total_item_bytes: i64 = conn.query_row(TOTAL_ITEM_BYTES_SQL, [], |row| row.get(0))?;
    let (candidate_events, candidate_event_bytes): (i64, i64) =
        conn.query_row(CANDIDATE_EVENTS_SQL, [cutoff], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let (candidate_items, candidate_item_bytes): (i64, i64) =
        conn.query_row(CANDIDATE_ITEMS_SQL, [cutoff], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let protected_active_threads: i64 =
        conn.query_row(PROTECTED_ACTIVE_THREADS_SQL, [], |row| row.get(0))?;
    Ok(HygieneSnapshot {
        candidate_events: non_negative_u64(candidate_events),
        candidate_items: non_negative_u64(candidate_items),
        reclaimable_bytes: non_negative_u64(candidate_event_bytes)
            .saturating_add(non_negative_u64(candidate_item_bytes)),
        total_tool_payload_bytes: non_negative_u64(total_event_bytes)
            .saturating_add(non_negative_u64(total_item_bytes)),
        protected_active_threads: non_negative_u64(protected_active_threads),
    })
}

impl Store {
    /// Read-only dry-run reporting eligible old tool-call payload rows and reclaimable bytes.
    pub fn preview_tool_call_hygiene(
        &self,
        retention_days: u32,
        now_iso: &str,
    ) -> Result<ToolCallHygieneReport> {
        let cutoff = retention_cutoff(retention_days, now_iso)?;
        let mut conn = self.reader();
        let tx = conn.transaction()?;
        let snap = query_snapshot(&tx, &cutoff)?;
        tx.finish()?;
        Ok(ToolCallHygieneReport {
            retention_days,
            candidate_events: snap.candidate_events,
            candidate_items: snap.candidate_items,
            reclaimable_bytes: snap.reclaimable_bytes,
            total_tool_payload_bytes: snap.total_tool_payload_bytes,
            protected_active_threads: snap.protected_active_threads,
            deleted_events: 0,
            deleted_items: 0,
            dry_run: true,
        })
    }

    /// Prunes eligible old tool-call payload rows older than `retention_days` on settled threads.
    /// Never touches active/running threads, recent rows, non-tool rows, or Crew/receipt tables.
    pub fn prune_old_tool_calls(
        &self,
        retention_days: u32,
        now_iso: &str,
    ) -> Result<ToolCallHygieneReport> {
        let cutoff = retention_cutoff(retention_days, now_iso)?;
        self.commit(|tx, _| {
            let snap = query_snapshot(tx, &cutoff)?;
            let deleted_events = tx.execute(DELETE_EVENTS_SQL, [&cutoff])? as u64;
            let deleted_items = tx.execute(DELETE_ITEMS_SQL, [&cutoff])? as u64;
            Ok(ToolCallHygieneReport {
                retention_days,
                candidate_events: snap.candidate_events,
                candidate_items: snap.candidate_items,
                reclaimable_bytes: snap.reclaimable_bytes,
                total_tool_payload_bytes: snap.total_tool_payload_bytes,
                protected_active_threads: snap.protected_active_threads,
                deleted_events,
                deleted_items,
                dry_run: false,
            })
        })
    }
}
