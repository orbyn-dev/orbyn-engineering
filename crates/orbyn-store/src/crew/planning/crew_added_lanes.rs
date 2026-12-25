//! Person-added review lanes (`lane-add` / `lane-after-pass` / `cancel-lane`).

use rusqlite::{OptionalExtension, Row, params};
use serde_json::json;

use super::crew::find_task;
use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};

/// A review lane explicitly added or queued by a person for a work task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddedLane {
    pub id: String,
    pub subject_id: String,
    pub lane: String,
    pub instructions: Option<String>,
    pub requested_engine: Option<String>,
    pub requested_tier: Option<String>,
    pub when_mode: String,
    pub after_pass: bool,
    pub lane_task_id: Option<String>,
    pub state: String,
    pub actor: String,
    pub created_unix: i64,
    pub updated_unix: i64,
}

pub(super) fn row(r: &Row<'_>) -> rusqlite::Result<AddedLane> {
    Ok(AddedLane {
        id: r.get("id")?,
        subject_id: r.get("subject_id")?,
        lane: r.get("lane")?,
        instructions: r.get("instructions")?,
        requested_engine: r.get("requested_engine")?,
        requested_tier: r.get("requested_tier")?,
        when_mode: r.get("when_mode")?,
        after_pass: r.get::<_, i64>("after_pass")? == 1,
        lane_task_id: r.get("lane_task_id")?,
        state: r.get("state")?,
        actor: r.get("actor")?,
        created_unix: r.get("created_unix")?,
        updated_unix: r.get("updated_unix")?,
    })
}

fn audit(
    tx: &rusqlite::Transaction<'_>,
    subject: &str,
    action: &str,
    detail: serde_json::Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: "user".into(),
            action: action.into(),
            target: subject.into(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail,
        },
    )?;
    Ok(())
}

impl Store {
    /// Every person-added lane entry for `subject`, oldest first.
    pub fn crew_added_lanes(&self, subject: &str) -> Result<Vec<AddedLane>> {
        let conn = self.reader();
        let mut q = conn.prepare(
            "SELECT * FROM crew_added_lanes WHERE subject_id = ?1 ORDER BY created_unix, rowid",
        )?;
        Ok(q.query_map([subject], row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Inserts a person-added lane entry after recording its audit event in the same transaction.
    pub fn insert_added_lane(&self, entry: &AddedLane) -> Result<AddedLane> {
        self.commit(|tx, _| {
            find_task(tx, &entry.subject_id)?;
            if let Some(lane_task_id) = &entry.lane_task_id {
                find_task(tx, lane_task_id)?;
            }
            audit(
                tx,
                &entry.subject_id,
                "crew.review.add_lane",
                json!({
                    "id": entry.id,
                    "lane": entry.lane,
                    "when_mode": entry.when_mode,
                    "after_pass": entry.after_pass,
                    "requested_engine": entry.requested_engine,
                    "requested_tier": entry.requested_tier,
                    "lane_task_id": entry.lane_task_id,
                    "state": entry.state,
                }),
            )?;
            tx.execute(
                "INSERT INTO crew_added_lanes (
                    id, subject_id, lane, instructions, requested_engine, requested_tier,
                    when_mode, after_pass, lane_task_id, state, actor, created_unix, updated_unix
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    entry.id,
                    entry.subject_id,
                    entry.lane,
                    entry.instructions,
                    entry.requested_engine,
                    entry.requested_tier,
                    entry.when_mode,
                    i64::from(entry.after_pass),
                    entry.lane_task_id,
                    entry.state,
                    entry.actor,
                    entry.created_unix,
                    entry.updated_unix,
                ],
            )?;
            Ok(tx.query_row(
                "SELECT * FROM crew_added_lanes WHERE id = ?1",
                [&entry.id],
                row,
            )?)
        })
    }

    /// Removes a tentative unlaunched added-lane reservation if it has not been launched or cancelled.
    pub fn delete_unlaunched_added_lane(&self, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM crew_added_lanes WHERE id = ?1 AND state = 'queued' AND lane_task_id IS NULL",
                [id],
            )?;
            Ok(())
        })
    }

    /// Marks a queued added lane as launched with its spawned reviewer task id.
    pub fn mark_added_lane_launched(&self, id: &str, lane_task_id: &str, now: i64) -> Result<()> {
        self.commit(|tx, _| {
            find_task(tx, lane_task_id)?;
            let changed = tx.execute(
                "UPDATE crew_added_lanes SET state = 'launched', lane_task_id = ?2, updated_unix = ?3
                 WHERE id = ?1 AND state = 'queued'",
                params![id, lane_task_id, now],
            )?;
            if changed == 0 {
                return Err(CoreError::NotFound("queued added lane".into()));
            }
            Ok(())
        })
    }

    /// Cancels a person-added lane after recording its audit event in the same transaction.
    pub fn cancel_added_lane(
        &self,
        id: &str,
        subject: &str,
        lane: &str,
        now: i64,
    ) -> Result<AddedLane> {
        self.commit(|tx, _| {
            let prior = tx
                .query_row(
                    "SELECT * FROM crew_added_lanes WHERE id = ?1 AND subject_id = ?2 AND lane = ?3",
                    params![id, subject, lane],
                    row,
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("added lane".into()))?;
            if prior.state == "cancelled" {
                return Ok(prior);
            }
            audit(
                tx,
                subject,
                "crew.review.cancel_lane",
                json!({
                    "id": prior.id,
                    "lane": prior.lane,
                    "lane_task_id": prior.lane_task_id,
                    "previous_state": prior.state,
                }),
            )?;
            tx.execute(
                "UPDATE crew_added_lanes SET state = 'cancelled', updated_unix = ?2 WHERE id = ?1",
                params![id, now],
            )?;
            Ok(tx.query_row(
                "SELECT * FROM crew_added_lanes WHERE id = ?1",
                [id],
                row,
            )?)
        })
    }
}
