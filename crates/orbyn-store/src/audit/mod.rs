//! Append-only audit log storage and queries.

use orbyn_contracts::AuditEvent;
use rusqlite::{Row, Transaction, params};
use serde_json::Value;

use crate::Store;
use crate::db::{parse_json, parse_wire, wire_name};
use crate::error::Result;
use crate::util::now;

/// One audit row. Rows are only ever inserted.
#[derive(Clone, Debug)]
pub struct AuditRecord {
    pub actor: String,
    pub action: String,
    pub target: String,
    pub decision: Option<orbyn_contracts::PolicyEffect>,
    pub source: String,
    pub thread_id: Option<String>,
    pub run_id: Option<String>,
    pub detail: Value,
}

impl Store {
    pub fn append_audit(&self, record: &AuditRecord) -> Result<i64> {
        self.commit(|tx, _| insert_audit(tx, record))
    }

    pub fn list_audit(&self, thread_id: Option<&str>, limit: u32) -> Result<Vec<AuditEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT id, ts, actor, action, target, decision, source, thread_id, run_id, detail
             FROM audit_events WHERE (?1 IS NULL OR thread_id = ?1)
             ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![thread_id, limit.min(1000)], audit_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn list_audit_by_action(
        &self,
        action: &str,
        thread_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<AuditEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT id, ts, actor, action, target, decision, source, thread_id, run_id, detail
             FROM audit_events
             WHERE action = ?1 AND (?2 IS NULL OR thread_id = ?2)
             ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(params![action, thread_id, limit.min(1000)], audit_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

pub(crate) fn insert_audit(tx: &Transaction<'_>, record: &AuditRecord) -> Result<i64> {
    crate::db::events_batch::exec_cached(
        tx,
        "INSERT INTO audit_events
            (ts, actor, action, target, decision, source, thread_id, run_id, detail)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            now(),
            record.actor,
            record.action,
            record.target,
            record.decision.map(wire_name).transpose()?,
            record.source,
            record.thread_id,
            record.run_id,
            serde_json::to_string(&record.detail)?,
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

pub(crate) fn audit_row(row: &Row<'_>) -> rusqlite::Result<AuditEvent> {
    let decision: Option<String> = row.get("decision")?;
    let detail: String = row.get("detail")?;
    Ok(AuditEvent {
        id: row.get("id")?,
        ts: row.get("ts")?,
        actor: row.get("actor")?,
        action: row.get("action")?,
        target: row.get("target")?,
        decision: decision.map(|text| parse_wire(5, text)).transpose()?,
        source: row.get("source")?,
        thread_id: row.get("thread_id")?,
        run_id: row.get("run_id")?,
        detail: parse_json(9, &detail)?,
    })
}
