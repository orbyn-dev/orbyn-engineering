//! Person-owned finding dismissals. Rows are immutable once recorded.

use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;
use serde_json::json;

use super::crew::find_task;
use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FindingDismissal {
    pub finding_id: String,
    pub subject_id: String,
    pub lane: String,
    pub actor: String,
    pub reason: Option<String>,
    pub created_unix: i64,
}

pub(super) fn row(r: &Row<'_>) -> rusqlite::Result<FindingDismissal> {
    Ok(FindingDismissal {
        finding_id: r.get("finding_id")?,
        subject_id: r.get("subject_id")?,
        lane: r.get("lane")?,
        actor: r.get("actor")?,
        reason: r.get("reason")?,
        created_unix: r.get("created_unix")?,
    })
}

impl Store {
    pub fn crew_finding_dismissals(&self, subject: &str) -> Result<Vec<FindingDismissal>> {
        let conn = self.reader();
        let mut q = conn.prepare(
            "SELECT * FROM crew_finding_dismissals WHERE subject_id = ?1 ORDER BY rowid",
        )?;
        Ok(q.query_map([subject], row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn dismiss_crew_finding(
        &self,
        subject: &str,
        finding_id: &str,
        lane: &str,
        reason: Option<&str>,
        now: i64,
    ) -> Result<FindingDismissal> {
        self.commit(|tx, _| {
            find_task(tx, subject)?;
            if let Some(existing) = tx
                .query_row(
                    "SELECT * FROM crew_finding_dismissals WHERE finding_id = ?1",
                    [finding_id],
                    row,
                )
                .optional()?
            {
                if existing.subject_id != subject {
                    return Err(CoreError::NotFound("finding".into()));
                }
                return Ok(existing);
            }
            insert_audit(
                tx,
                &AuditRecord {
                    actor: "user".into(),
                    action: "crew.review.dismiss_finding".into(),
                    target: subject.into(),
                    decision: None,
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: json!({"finding": finding_id, "lane": lane, "reason": reason}),
                },
            )?;
            tx.execute(
                "INSERT INTO crew_finding_dismissals (finding_id, subject_id, lane, actor, reason, created_unix)
                 VALUES (?1, ?2, ?3, 'person', ?4, ?5)",
                params![finding_id, subject, lane, reason, now],
            )?;
            Ok(tx.query_row(
                "SELECT * FROM crew_finding_dismissals WHERE finding_id = ?1",
                [finding_id],
                row,
            )?)
        })
    }
}
