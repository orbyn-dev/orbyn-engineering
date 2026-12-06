//! The one read-change-write of the redaction settings, with its audit row in the same
//! transaction, so two edits cannot lose each other and a widening is never unrecorded.

use rusqlite::OptionalExtension;

use super::{AuditRecord, Store, insert_audit};
use crate::error::Result;

/// The settings key. It is not a `pref:` key and not `server_settings`, so the account's
/// settings sync (an allowlist of preference keys) never reads or writes it.
pub const REDACTION_KEY: &str = "redaction";

/// One stored row contributing to the read-only redaction ledger (`crew_autopilot_events` or `redaction.*` audit).
#[derive(Clone, Debug)]
pub struct StoredRedactionLedgerRow {
    pub source_kind: String,
    pub row_id: i64,
    pub at: String,
    pub task_id: Option<String>,
    pub kind: String,
    pub body_or_detail: String,
    pub thread_id: Option<String>,
    pub target: Option<String>,
}

impl Store {
    pub fn redaction_json(&self) -> Result<Option<String>> {
        self.setting(REDACTION_KEY)
    }

    /// Reads one page of stored redaction ledger entries across Crew ledger rows and `redaction.*` audit rows,
    /// newest first, without modifying any table or schema.
    pub fn redaction_ledger_page(
        &self,
        thread_id: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<(Vec<StoredRedactionLedgerRow>, u32)> {
        let conn = self.reader();
        let total: u32 = conn.query_row(
            "SELECT COUNT(*) FROM (
                SELECT e.id
                FROM crew_autopilot_events e
                LEFT JOIN crew_runs r ON r.task_id = e.task_id
                WHERE (?1 IS NULL OR r.lead_thread_id = ?1 OR r.worker_thread_id = ?1)
                UNION ALL
                SELECT a.id
                FROM audit_events a
                WHERE a.action LIKE 'redaction.%'
                  AND (?1 IS NULL OR a.thread_id = ?1)
            )",
            [thread_id],
            |row| row.get(0),
        )?;
        let mut statement = conn.prepare(
            "SELECT source_kind, row_id, at, task_id, kind, body_or_detail, thread_id, target
             FROM (
                SELECT
                    'crew' AS source_kind,
                    e.id AS row_id,
                    e.at AS at,
                    e.task_id AS task_id,
                    e.kind AS kind,
                    e.body AS body_or_detail,
                    CASE
                        WHEN ?1 IS NOT NULL AND r.worker_thread_id = ?1 THEN r.worker_thread_id
                        ELSE COALESCE(r.worker_thread_id, r.lead_thread_id)
                    END AS thread_id,
                    NULL AS target
                FROM crew_autopilot_events e
                LEFT JOIN crew_runs r ON r.task_id = e.task_id
                WHERE (?1 IS NULL OR r.lead_thread_id = ?1 OR r.worker_thread_id = ?1)
                UNION ALL
                SELECT
                    'settings' AS source_kind,
                    a.id AS row_id,
                    a.ts AS at,
                    NULL AS task_id,
                    a.action AS kind,
                    a.detail AS body_or_detail,
                    a.thread_id AS thread_id,
                    a.target AS target
                FROM audit_events a
                WHERE a.action LIKE 'redaction.%'
                  AND (?1 IS NULL OR a.thread_id = ?1)
             )
             ORDER BY at DESC, row_id DESC
             LIMIT ?2 OFFSET ?3",
        )?;
        let rows = statement
            .query_map(
                rusqlite::params![thread_id, i64::from(limit), i64::from(offset)],
                |row| {
                    Ok(StoredRedactionLedgerRow {
                        source_kind: row.get(0)?,
                        row_id: row.get(1)?,
                        at: row.get(2)?,
                        task_id: row.get(3)?,
                        kind: row.get(4)?,
                        body_or_detail: row.get(5)?,
                        thread_id: row.get(6)?,
                        target: row.get(7)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((rows, total))
    }

    /// Reads the stored document, lets `change` return the new one, the audit row to keep (a
    /// change that widens what leaves) and a result, and writes all in one transaction.
    pub(crate) fn change_redaction<T>(
        &self,
        change: impl FnOnce(Option<String>) -> Result<(String, Option<AuditRecord>, T)>,
    ) -> Result<T> {
        self.commit(|tx, _| {
            let old: Option<String> = tx
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    [REDACTION_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            let (new, audit, out) = change(old)?;
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                rusqlite::params![REDACTION_KEY, new],
            )?;
            if let Some(record) = audit {
                insert_audit(tx, &record)?;
            }
            Ok(out)
        })
    }
}
