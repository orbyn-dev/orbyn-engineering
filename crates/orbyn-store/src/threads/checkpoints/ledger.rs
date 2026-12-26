//! Durable structured handoff ledger and per-engine session watermarks.

use orbyn_contracts::{
    ContextHandoff, ContextHandoffStrategy, HandoffStatus, HistoricalItem,
    ProviderThreadSessionWatermark,
};
use rusqlite::{OptionalExtension, Row, params};

use crate::error::{CoreError, Result};
use crate::util::now;
use crate::{Store, parse_json, parse_wire, wire_name};

fn to_sqlite_i64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value)
        .map_err(|_| CoreError::Invalid(format!("{field} exceeds SQLite integer range")))
}

fn u64_from_sql(index: usize, value: i64) -> rusqlite::Result<u64> {
    u64::try_from(value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Integer,
            Box::new(error),
        )
    })
}

fn opt_u64_from_sql(index: usize, value: Option<i64>) -> rusqlite::Result<Option<u64>> {
    value.map(|v| u64_from_sql(index, v)).transpose()
}

fn context_handoff_row(row: &Row<'_>) -> rusqlite::Result<ContextHandoff> {
    let strategy: ContextHandoffStrategy = parse_wire(4, row.get("strategy")?)?;
    let status: HandoffStatus = parse_wire(5, row.get("status")?)?;
    let included_items: Vec<HistoricalItem> =
        parse_json(8, &row.get::<_, String>("included_items_json")?)?;
    let omitted_item_ids: Vec<String> =
        parse_json(9, &row.get::<_, String>("omitted_item_ids_json")?)?;
    Ok(ContextHandoff {
        id: row.get("id")?,
        thread_id: row.get("thread_id")?,
        source_engine: row.get("source_engine")?,
        target_engine: row.get("target_engine")?,
        strategy,
        status,
        through_seq: row.get("through_seq")?,
        summary_text: row.get("summary_text")?,
        included_items,
        omitted_item_ids,
        omitted_count: u64_from_sql(10, row.get("omitted_count")?)?,
        estimated_tokens: u64_from_sql(11, row.get("estimated_tokens")?)?,
        token_budget: u64_from_sql(12, row.get("token_budget")?)?,
        created_at: row.get("created_at")?,
        consumed_at: row.get("consumed_at")?,
        consumed_by_run_id: row.get("consumed_by_run_id")?,
    })
}

fn watermark_row(row: &Row<'_>) -> rusqlite::Result<ProviderThreadSessionWatermark> {
    Ok(ProviderThreadSessionWatermark {
        thread_id: row.get("thread_id")?,
        engine: row.get("engine")?,
        engine_session: row.get("engine_session")?,
        last_seen_run_ordinal: row.get("last_seen_run_ordinal")?,
        last_seen_seq: row.get("last_seen_seq")?,
        last_used_tokens: opt_u64_from_sql(5, row.get("last_used_tokens")?)?,
        last_max_tokens: opt_u64_from_sql(6, row.get("last_max_tokens")?)?,
        auto_compact_threshold: opt_u64_from_sql(7, row.get("auto_compact_threshold")?)?,
        updated_at: row.get("updated_at")?,
    })
}

impl Store {
    /// Atomically supersedes any existing `ready` handoff for `handoff.thread_id`
    /// and inserts the new row with `status = "ready"`.
    pub fn create_context_handoff(&self, handoff: &ContextHandoff) -> Result<()> {
        let strategy = wire_name(handoff.strategy)?;
        let status = wire_name(HandoffStatus::Ready)?;
        let included_items_json = serde_json::to_string(&handoff.included_items)?;
        let omitted_item_ids_json = serde_json::to_string(&handoff.omitted_item_ids)?;
        let omitted_count = to_sqlite_i64(handoff.omitted_count, "omitted_count")?;
        let estimated_tokens = to_sqlite_i64(handoff.estimated_tokens, "estimated_tokens")?;
        let token_budget = to_sqlite_i64(handoff.token_budget, "token_budget")?;
        let created_at = if handoff.created_at.is_empty() {
            now()
        } else {
            handoff.created_at.clone()
        };
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE context_handoffs
                 SET status = 'superseded'
                 WHERE thread_id = ?1 AND status = 'ready'",
                [&handoff.thread_id],
            )?;
            tx.execute(
                "INSERT INTO context_handoffs (
                    id, thread_id, source_engine, target_engine, strategy, status,
                    through_seq, summary_text, included_items_json, omitted_item_ids_json,
                    omitted_count, estimated_tokens, token_budget, created_at,
                    consumed_at, consumed_by_run_id
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    handoff.id,
                    handoff.thread_id,
                    handoff.source_engine,
                    handoff.target_engine,
                    strategy,
                    status,
                    handoff.through_seq,
                    handoff.summary_text,
                    included_items_json,
                    omitted_item_ids_json,
                    omitted_count,
                    estimated_tokens,
                    token_budget,
                    created_at,
                    None::<&str>,
                    None::<&str>,
                ],
            )?;
            Ok(())
        })
    }

    pub fn latest_ready_context_handoff(&self, thread_id: &str) -> Result<Option<ContextHandoff>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT id, thread_id, source_engine, target_engine, strategy, status,
                        through_seq, summary_text, included_items_json, omitted_item_ids_json,
                        omitted_count, estimated_tokens, token_budget, created_at,
                        consumed_at, consumed_by_run_id
                 FROM context_handoffs
                 WHERE thread_id = ?1 AND status = 'ready'
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT 1",
                [thread_id],
                context_handoff_row,
            )
            .optional()?)
    }

    pub fn get_context_handoff(&self, id: &str) -> Result<Option<ContextHandoff>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT id, thread_id, source_engine, target_engine, strategy, status,
                        through_seq, summary_text, included_items_json, omitted_item_ids_json,
                        omitted_count, estimated_tokens, token_budget, created_at,
                        consumed_at, consumed_by_run_id
                 FROM context_handoffs
                 WHERE id = ?1",
                [id],
                context_handoff_row,
            )
            .optional()?)
    }

    pub fn list_context_handoffs(&self, thread_id: &str) -> Result<Vec<ContextHandoff>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT id, thread_id, source_engine, target_engine, strategy, status,
                    through_seq, summary_text, included_items_json, omitted_item_ids_json,
                    omitted_count, estimated_tokens, token_budget, created_at,
                    consumed_at, consumed_by_run_id
             FROM context_handoffs
             WHERE thread_id = ?1
             ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = statement.query_map([thread_id], context_handoff_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn consume_context_handoff(&self, id: &str, run_id: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let updated = tx.execute(
                "UPDATE context_handoffs
                 SET status = 'consumed', consumed_at = ?2, consumed_by_run_id = ?3
                 WHERE id = ?1 AND status = 'ready'",
                params![id, now(), run_id],
            )?;
            Ok(updated > 0)
        })
    }

    pub fn supersede_ready_context_handoffs(&self, thread_id: &str) -> Result<usize> {
        self.commit(|tx, _| {
            let updated = tx.execute(
                "UPDATE context_handoffs
                 SET status = 'superseded'
                 WHERE thread_id = ?1 AND status = 'ready'",
                [thread_id],
            )?;
            Ok(updated)
        })
    }

    pub fn upsert_provider_session_watermark(
        &self,
        watermark: &ProviderThreadSessionWatermark,
    ) -> Result<()> {
        let last_used_tokens = watermark
            .last_used_tokens
            .map(|v| to_sqlite_i64(v, "last_used_tokens"))
            .transpose()?;
        let last_max_tokens = watermark
            .last_max_tokens
            .map(|v| to_sqlite_i64(v, "last_max_tokens"))
            .transpose()?;
        let auto_compact_threshold = watermark
            .auto_compact_threshold
            .map(|v| to_sqlite_i64(v, "auto_compact_threshold"))
            .transpose()?;
        let updated_at = if watermark.updated_at.is_empty() {
            now()
        } else {
            watermark.updated_at.clone()
        };
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO provider_thread_sessions (
                    thread_id, engine, engine_session, last_seen_run_ordinal,
                    last_seen_seq, last_used_tokens, last_max_tokens,
                    auto_compact_threshold, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (thread_id, engine) DO UPDATE SET
                    engine_session = excluded.engine_session,
                    last_seen_run_ordinal = excluded.last_seen_run_ordinal,
                    last_seen_seq = excluded.last_seen_seq,
                    last_used_tokens = excluded.last_used_tokens,
                    last_max_tokens = excluded.last_max_tokens,
                    auto_compact_threshold = excluded.auto_compact_threshold,
                    updated_at = excluded.updated_at",
                params![
                    watermark.thread_id,
                    watermark.engine,
                    watermark.engine_session,
                    watermark.last_seen_run_ordinal,
                    watermark.last_seen_seq,
                    last_used_tokens,
                    last_max_tokens,
                    auto_compact_threshold,
                    updated_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn provider_session_watermark(
        &self,
        thread_id: &str,
        engine: &str,
    ) -> Result<Option<ProviderThreadSessionWatermark>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT thread_id, engine, engine_session, last_seen_run_ordinal,
                        last_seen_seq, last_used_tokens, last_max_tokens,
                        auto_compact_threshold, updated_at
                 FROM provider_thread_sessions
                 WHERE thread_id = ?1 AND engine = ?2",
                params![thread_id, engine],
                watermark_row,
            )
            .optional()?)
    }

    pub fn list_provider_session_watermarks(
        &self,
        thread_id: &str,
    ) -> Result<Vec<ProviderThreadSessionWatermark>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT thread_id, engine, engine_session, last_seen_run_ordinal,
                    last_seen_seq, last_used_tokens, last_max_tokens,
                    auto_compact_threshold, updated_at
             FROM provider_thread_sessions
             WHERE thread_id = ?1
             ORDER BY updated_at DESC, engine ASC",
        )?;
        let rows = statement.query_map([thread_id], watermark_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// Only the active session was rolled back. A different provider can remember
/// a failed or cancelled turn even when its completion watermark predates it.
pub(super) fn rewind_sessions(
    tx: &rusqlite::Transaction<'_>,
    thread_id: &str,
    through: i64,
    handoff: Option<&str>,
    moved: Option<&super::NativeSessionMove<'_>>,
) -> Result<()> {
    if let Some(handoff) = handoff {
        tx.execute(
            "UPDATE threads SET handoff = ?2, engine_session = NULL WHERE id = ?1",
            params![thread_id, handoff],
        )?;
    }
    tx.execute(
        "DELETE FROM provider_thread_sessions WHERE thread_id = ?1
           AND (?2 OR last_seen_seq > ?3 OR NOT EXISTS (
             SELECT 1 FROM threads t WHERE t.id = ?1
               AND t.engine = provider_thread_sessions.engine
               AND t.engine_session = provider_thread_sessions.engine_session))",
        params![thread_id, handoff.is_some() || moved.is_some(), through],
    )?;
    Ok(())
}
