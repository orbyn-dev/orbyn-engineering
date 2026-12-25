//! Durable state for Connected Conditional Routines and 7-day deduplication receipts.
//! Every mutation verifies project trust, enforces cycle/dedup invariants atomically inside
//! an IMMEDIATE SQLite transaction, and writes an append-only audit row BEFORE mutating.

use orbyn_contracts::{
    CrewRoutineChain, CrewRoutineReceipt, RoutineActionKind, RoutineReceiptStatus,
    RoutineTriggerKind, RoutineTriggerOutcome,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
pub mod dag;
use crate::error::{CoreError, Result};
use crate::util::parse_time;

/// Returns true when `hour_utc` falls inside `[start, end)` (supports midnight wrap-around).
pub fn is_in_quiet_hours(hour_utc: u8, start: Option<u8>, end: Option<u8>) -> bool {
    let (Some(s), Some(e)) = (start, end) else {
        return false;
    };
    if s < e {
        hour_utc >= s && hour_utc < e
    } else if s > e {
        hour_utc >= s || hour_utc < e
    } else {
        false
    }
}

const MAX_ROUTINES_PER_PROJECT: usize = 200;
const MAX_RECEIPTS_PER_QUERY: usize = 200;

/// Parameters for creating a conditional routine chain.
pub struct CreateRoutineChainParams<'a> {
    pub id: &'a str,
    pub project_id: &'a str,
    pub name: &'a str,
    pub trigger_kind: RoutineTriggerKind,
    pub next_routine_id: Option<&'a str>,
    pub action_kind: RoutineActionKind,
    pub requires_approval: bool,
    pub quiet_hours_start: Option<u8>,
    pub quiet_hours_end: Option<u8>,
    pub enabled: bool,
    pub created_by: &'a str,
    pub now_ts: &'a str,
}

/// Parameters for atomically evaluating and recording a conditional routine trigger.
/// Deterministic action details recorded with one dispatch receipt audit.
pub struct RoutineExecutionAudit<'a> {
    pub project_id: &'a str,
    pub routine_id: &'a str,
    pub source_revision: &'a str,
    pub action_kind: RoutineActionKind,
    pub hop_count: u32,
    pub detail: serde_json::Value,
}

pub struct EvaluateRoutineTriggerParams<'a> {
    pub project_id: &'a str,
    pub routine_id: &'a str,
    pub source_revision: &'a str,
    pub hop_count: u32,
    pub max_hops: u32,
    pub current_hour_utc: u8,
    pub has_approval: bool,
    pub now_unix: i64,
    pub now_ts: &'a str,
    pub cutoff_ts: &'a str,
    pub retention_secs: i64,
}

fn check_trusted(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
    let owner = tx
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(tx, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

fn check_trusted_conn(conn: &Connection, project_id: &str) -> Result<()> {
    let owner = conn
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(conn, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

fn audit(
    tx: &Transaction<'_>,
    project_id: &str,
    action: &str,
    actor: &str,
    detail: serde_json::Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: format!("crew.routines.{action}"),
            target: project_id.to_owned(),
            decision: None,
            source: "crew".into(),
            thread_id: None,
            run_id: None,
            detail,
        },
    )?;
    Ok(())
}

fn chain_from_row(row: &rusqlite::Row<'_>) -> Result<CrewRoutineChain> {
    let trigger_raw: String = row.get(3)?;
    let trigger_kind = RoutineTriggerKind::parse_str(&trigger_raw).ok_or_else(|| {
        CoreError::Internal(format!("invalid routine trigger_kind: {trigger_raw}"))
    })?;
    let action_raw: String = row.get(5)?;
    let action_kind = RoutineActionKind::parse_str(&action_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid routine action_kind: {action_raw}")))?;
    let requires_approval: i64 = row.get(6)?;
    let quiet_hours_start: Option<i64> = row.get(7)?;
    let quiet_hours_end: Option<i64> = row.get(8)?;
    let enabled: i64 = row.get(9)?;
    Ok(CrewRoutineChain {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        trigger_kind,
        next_routine_id: row.get(4)?,
        action_kind,
        requires_approval: requires_approval != 0,
        quiet_hours_start: quiet_hours_start.and_then(|v| u8::try_from(v).ok()),
        quiet_hours_end: quiet_hours_end.and_then(|v| u8::try_from(v).ok()),
        enabled: enabled != 0,
        created_by: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn receipt_from_row(row: &rusqlite::Row<'_>) -> Result<CrewRoutineReceipt> {
    let hop_count: i64 = row.get(3)?;
    let status_raw: String = row.get(4)?;
    let status = RoutineReceiptStatus::parse_str(&status_raw).ok_or_else(|| {
        CoreError::Internal(format!("invalid routine receipt status: {status_raw}"))
    })?;
    Ok(CrewRoutineReceipt {
        routine_id: row.get(0)?,
        project_id: row.get(1)?,
        source_revision: row.get(2)?,
        hop_count: u32::try_from(hop_count.max(0)).unwrap_or(0),
        status,
        recorded_at: row.get(5)?,
    })
}

fn fetch_chain(conn: &Connection, project_id: &str, routine_id: &str) -> Result<CrewRoutineChain> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, name, trigger_kind, next_routine_id, action_kind,
                requires_approval, quiet_hours_start, quiet_hours_end, enabled,
                created_by, created_at, updated_at
         FROM crew_routine_chains
         WHERE project_id = ?1 AND id = ?2",
    )?;
    let mut rows = stmt.query(params![project_id, routine_id])?;
    match rows.next()? {
        Some(row) => chain_from_row(row),
        None => Err(CoreError::NotFound("routine_chain".into())),
    }
}

fn list_chains_in_conn(conn: &Connection, project_id: &str) -> Result<Vec<CrewRoutineChain>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, name, trigger_kind, next_routine_id, action_kind,
                requires_approval, quiet_hours_start, quiet_hours_end, enabled,
                created_by, created_at, updated_at
         FROM crew_routine_chains
         WHERE project_id = ?1
         ORDER BY created_at ASC, id ASC
         LIMIT ?2",
    )?;
    let mut rows = stmt.query(params![project_id, MAX_ROUTINES_PER_PROJECT as i64])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(chain_from_row(row)?);
    }
    Ok(out)
}

fn fetch_receipt_in_conn(
    conn: &Connection,
    project_id: &str,
    routine_id: &str,
    source_revision: &str,
) -> Result<Option<CrewRoutineReceipt>> {
    let mut stmt = conn.prepare(
        "SELECT routine_id, project_id, source_revision, hop_count, status, recorded_at
         FROM crew_routine_receipts
         WHERE project_id = ?1 AND routine_id = ?2 AND source_revision = ?3",
    )?;
    let mut rows = stmt.query(params![project_id, routine_id, source_revision])?;
    match rows.next()? {
        Some(row) => Ok(Some(receipt_from_row(row)?)),
        None => Ok(None),
    }
}

fn upsert_receipt(
    tx: &Transaction<'_>,
    p: &EvaluateRoutineTriggerParams<'_>,
    status: RoutineReceiptStatus,
    actor: &str,
) -> Result<()> {
    audit(
        tx,
        p.project_id,
        "receipt",
        actor,
        json!({
            "routineId": p.routine_id,
            "sourceRevision": p.source_revision,
            "hopCount": p.hop_count,
            "status": status.as_str(),
        }),
    )?;
    tx.execute(
        "INSERT INTO crew_routine_receipts (
            routine_id, project_id, source_revision, hop_count, status, recorded_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(routine_id, source_revision) DO UPDATE SET
            hop_count = excluded.hop_count,
            status = excluded.status,
            recorded_at = excluded.recorded_at",
        params![
            p.routine_id,
            p.project_id,
            p.source_revision,
            i64::from(p.hop_count),
            status.as_str(),
            p.now_ts,
        ],
    )?;
    Ok(())
}

impl Store {
    pub fn list_crew_routine_chains(&self, project_id: &str) -> Result<Vec<CrewRoutineChain>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        list_chains_in_conn(&conn, project_id)
    }

    pub fn create_crew_routine_chain(
        &self,
        p: CreateRoutineChainParams<'_>,
    ) -> Result<CrewRoutineChain> {
        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;
            let existing = list_chains_in_conn(tx, p.project_id)?;
            if existing.len() >= MAX_ROUTINES_PER_PROJECT {
                return Err(CoreError::Invalid(format!(
                    "project routine chain limit ({MAX_ROUTINES_PER_PROJECT}) reached."
                )));
            }
            if let Some(next_id) = p.next_routine_id {
                fetch_chain(tx, p.project_id, next_id)?;
            }
            if dag::makes_loop(&existing, p.id, p.next_routine_id) {
                return Err(CoreError::Invalid(
                    "routine chain would create a cycle.".into(),
                ));
            }
            audit(
                tx,
                p.project_id,
                "create",
                p.created_by,
                json!({
                    "routineId": p.id,
                    "triggerKind": p.trigger_kind.as_str(),
                    "actionKind": p.action_kind.as_str(),
                    "nextRoutineId": p.next_routine_id,
                    "requiresApproval": p.requires_approval,
                }),
            )?;
            tx.execute(
                "INSERT INTO crew_routine_chains (
                    id, project_id, name, trigger_kind, next_routine_id, action_kind,
                    requires_approval, quiet_hours_start, quiet_hours_end, enabled,
                    created_by, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    p.id,
                    p.project_id,
                    p.name,
                    p.trigger_kind.as_str(),
                    p.next_routine_id,
                    p.action_kind.as_str(),
                    i64::from(p.requires_approval),
                    p.quiet_hours_start.map(i64::from),
                    p.quiet_hours_end.map(i64::from),
                    i64::from(p.enabled),
                    p.created_by,
                    p.now_ts,
                    p.now_ts,
                ],
            )?;
            fetch_chain(tx, p.project_id, p.id)
        })
    }

    pub fn update_crew_routine_next(
        &self,
        project_id: &str,
        routine_id: &str,
        next_routine_id: Option<&str>,
        actor: &str,
        updated_at: &str,
    ) -> Result<CrewRoutineChain> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            fetch_chain(tx, project_id, routine_id)?;
            if let Some(next_id) = next_routine_id {
                fetch_chain(tx, project_id, next_id)?;
            }
            let existing = list_chains_in_conn(tx, project_id)?;
            if dag::makes_loop(&existing, routine_id, next_routine_id) {
                return Err(CoreError::Invalid(
                    "routine chain link would create a cycle.".into(),
                ));
            }
            audit(
                tx,
                project_id,
                "link",
                actor,
                json!({
                    "routineId": routine_id,
                    "nextRoutineId": next_routine_id,
                }),
            )?;
            tx.execute(
                "UPDATE crew_routine_chains
                 SET next_routine_id = ?1, updated_at = ?2
                 WHERE project_id = ?3 AND id = ?4",
                params![next_routine_id, updated_at, project_id, routine_id],
            )?;
            fetch_chain(tx, project_id, routine_id)
        })
    }

    pub fn delete_crew_routine_chain(
        &self,
        project_id: &str,
        routine_id: &str,
        actor: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            fetch_chain(tx, project_id, routine_id)?;
            audit(
                tx,
                project_id,
                "delete",
                actor,
                json!({ "routineId": routine_id }),
            )?;
            tx.execute(
                "DELETE FROM crew_routine_chains WHERE project_id = ?1 AND id = ?2",
                params![project_id, routine_id],
            )?;
            Ok(())
        })
    }

    pub fn list_crew_routine_receipts_by_status(
        &self,
        project_id: &str,
        status: RoutineReceiptStatus,
    ) -> Result<Vec<CrewRoutineReceipt>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT routine_id, project_id, source_revision, hop_count, status, recorded_at
             FROM crew_routine_receipts
             WHERE project_id = ?1 AND status = ?2
             ORDER BY recorded_at DESC
             LIMIT ?3",
        )?;
        let mut rows = stmt.query(params![
            project_id,
            status.as_str(),
            MAX_RECEIPTS_PER_QUERY as i64
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(receipt_from_row(row)?);
        }
        Ok(out)
    }

    pub fn get_crew_routine_receipt(
        &self,
        project_id: &str,
        routine_id: &str,
        source_revision: &str,
    ) -> Result<Option<CrewRoutineReceipt>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        fetch_receipt_in_conn(&conn, project_id, routine_id, source_revision)
    }

    /// Moves a dispatched receipt to its terminal status after the action executes.
    pub fn complete_crew_routine_receipt(
        &self,
        project_id: &str,
        routine_id: &str,
        source_revision: &str,
        status: RoutineReceiptStatus,
        actor: &str,
        now_ts: &str,
    ) -> Result<CrewRoutineReceipt> {
        if !matches!(
            status,
            RoutineReceiptStatus::Completed | RoutineReceiptStatus::Failed
        ) {
            return Err(CoreError::Invalid(
                "routine completion status must be completed or failed.".into(),
            ));
        }
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let existing = fetch_receipt_in_conn(tx, project_id, routine_id, source_revision)?
                .ok_or_else(|| CoreError::NotFound("routine_receipt".into()))?;
            audit(
                tx,
                project_id,
                "complete",
                actor,
                json!({
                    "routineId": routine_id,
                    "sourceRevision": source_revision,
                    "previousStatus": existing.status.as_str(),
                    "status": status.as_str(),
                }),
            )?;
            tx.execute(
                "UPDATE crew_routine_receipts SET status = ?1, recorded_at = ?2
                 WHERE project_id = ?3 AND routine_id = ?4 AND source_revision = ?5",
                params![
                    status.as_str(),
                    now_ts,
                    project_id,
                    routine_id,
                    source_revision
                ],
            )?;
            fetch_receipt_in_conn(tx, project_id, routine_id, source_revision)?
                .ok_or_else(|| CoreError::NotFound("routine_receipt".into()))
        })
    }

    /// Records the deterministic action details that executed for a dispatch receipt.
    pub fn record_crew_routine_execution_audit(
        &self,
        p: RoutineExecutionAudit<'_>,
        actor: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;
            audit(
                tx,
                p.project_id,
                "action_executed",
                actor,
                json!({
                    "routineId": p.routine_id,
                    "sourceRevision": p.source_revision,
                    "actionKind": p.action_kind.as_str(),
                    "hopCount": p.hop_count,
                    "detail": p.detail,
                }),
            )
        })
    }

    /// Atomically evaluates hop limit, 7-day receipt deduplication, quiet hours, and
    /// human approval gating inside one IMMEDIATE SQLite transaction (zero TOCTOU).
    pub fn evaluate_and_record_routine_trigger(
        &self,
        p: &EvaluateRoutineTriggerParams<'_>,
    ) -> Result<RoutineTriggerOutcome> {
        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;
            let chain = fetch_chain(tx, p.project_id, p.routine_id)?;
            if !chain.enabled {
                return Ok(RoutineTriggerOutcome::Disabled);
            }
            if p.hop_count >= p.max_hops {
                audit(
                    tx,
                    p.project_id,
                    "hop_limit_exceeded",
                    "crew",
                    json!({
                        "routineId": p.routine_id,
                        "sourceRevision": p.source_revision,
                        "hopCount": p.hop_count,
                        "maxHops": p.max_hops,
                    }),
                )?;
                return Ok(RoutineTriggerOutcome::HopLimitExceeded);
            }

            tx.execute(
                "DELETE FROM crew_routine_receipts
                 WHERE project_id = ?1 AND recorded_at < ?2",
                params![p.project_id, p.cutoff_ts],
            )?;

            let mut resuming_approved_pause = false;
            if let Some(existing) =
                fetch_receipt_in_conn(tx, p.project_id, p.routine_id, p.source_revision)?
            {
                let within_window = parse_time(&existing.recorded_at)
                    .map(|recorded_unix| p.now_unix - recorded_unix < p.retention_secs)
                    .unwrap_or(true);
                if within_window {
                    if existing.status == RoutineReceiptStatus::PausedForApproval && p.has_approval
                    {
                        resuming_approved_pause = true;
                    } else if existing.status != RoutineReceiptStatus::SkippedQuietHours {
                        return Ok(RoutineTriggerOutcome::AlreadyProcessed);
                    }
                }
            }

            // Never overwrite a PausedForApproval receipt when the human owner explicitly
            // approves and resumes it. A quiet-hours skip is an audit event, not a 7-day
            // dedup receipt, so the same revision can dispatch once quiet hours end.
            if !resuming_approved_pause
                && is_in_quiet_hours(
                    p.current_hour_utc,
                    chain.quiet_hours_start,
                    chain.quiet_hours_end,
                )
            {
                audit(
                    tx,
                    p.project_id,
                    "skipped_quiet_hours",
                    "crew",
                    json!({
                        "routineId": p.routine_id,
                        "sourceRevision": p.source_revision,
                        "hopCount": p.hop_count,
                        "hourUtc": p.current_hour_utc,
                    }),
                )?;
                return Ok(RoutineTriggerOutcome::SkippedQuietHours);
            }

            let needs_approval = chain.requires_approval || chain.action_kind.is_mutating();
            if needs_approval && !p.has_approval {
                upsert_receipt(tx, p, RoutineReceiptStatus::PausedForApproval, "crew")?;
                return Ok(RoutineTriggerOutcome::PausedForApproval);
            }

            let actor = if p.has_approval { "person" } else { "crew" };
            upsert_receipt(tx, p, RoutineReceiptStatus::Dispatched, actor)?;
            Ok(RoutineTriggerOutcome::Dispatched)
        })
    }
}
