//! Durable state for Crew Continuity & Explicit Authorized Fallback Policy.
//! Every mutation verifies project trust and writes an append-only audit row BEFORE mutating.

use orbyn_contracts::{
    CheckpointStatus, CrewFallbackPolicy, CrewProviderHold, CrewWorkerCheckpoint,
    FallbackPolicyMode, FallbackTarget, ProviderHoldReason, ReplaySafetyClass,
    SaveCheckpointRequest, SetFallbackPolicyRequest,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now, parse_time, unix_now};

const MAX_CHECKPOINTS_PER_PROJECT: usize = 500;
const MAX_HOLDS_PER_PROJECT: usize = 200;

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
    thread_id: Option<String>,
    run_id: Option<String>,
    detail: serde_json::Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: format!("crew.continuity.{action}"),
            target: project_id.to_owned(),
            decision: None,
            source: "crew".into(),
            thread_id,
            run_id,
            detail,
        },
    )?;
    Ok(())
}

fn decode_string_vec(raw: &str, field: &str) -> Result<Vec<String>> {
    serde_json::from_str(raw)
        .map_err(|error| CoreError::Internal(format!("invalid {field} json: {error}")))
}

fn checkpoint_from_row(row: &rusqlite::Row<'_>) -> Result<CrewWorkerCheckpoint> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let run_id: String = row.get(2)?;
    let bot_id: String = row.get(3)?;
    let thread_id: Option<String> = row.get(4)?;
    let objective: String = row.get(5)?;
    let completed_steps_json: String = row.get(6)?;
    let changed_files_json: String = row.get(7)?;
    let assumptions_json: String = row.get(8)?;
    let remaining_tasks_json: String = row.get(9)?;
    let verified_evidence_json: String = row.get(10)?;
    let checkpoint_ref: Option<String> = row.get(11)?;
    let replay_safety_raw: String = row.get(12)?;
    let interruption_reason: Option<String> = row.get(13)?;
    let status_raw: String = row.get(14)?;
    let created_at: String = row.get(15)?;
    let updated_at: String = row.get(16)?;

    let replay_safety = ReplaySafetyClass::parse_str(&replay_safety_raw).ok_or_else(|| {
        CoreError::Internal(format!("invalid replay_safety: {replay_safety_raw}"))
    })?;
    let status = CheckpointStatus::parse_str(&status_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid checkpoint status: {status_raw}")))?;

    Ok(CrewWorkerCheckpoint {
        id,
        project_id,
        run_id,
        bot_id,
        thread_id,
        objective,
        completed_steps: decode_string_vec(&completed_steps_json, "completed_steps")?,
        changed_files: decode_string_vec(&changed_files_json, "changed_files")?,
        assumptions: decode_string_vec(&assumptions_json, "assumptions")?,
        remaining_tasks: decode_string_vec(&remaining_tasks_json, "remaining_tasks")?,
        verified_evidence: decode_string_vec(&verified_evidence_json, "verified_evidence")?,
        checkpoint_ref,
        replay_safety,
        interruption_reason,
        status,
        created_at,
        updated_at,
    })
}

fn hold_from_row(row: &rusqlite::Row<'_>) -> Result<CrewProviderHold> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let provider: String = row.get(2)?;
    let model: String = row.get(3)?;
    let reason_raw: String = row.get(4)?;
    let held_until: String = row.get(5)?;
    let created_at: String = row.get(6)?;
    let cleared_at: Option<String> = row.get(7)?;
    let reason = ProviderHoldReason::parse_str(&reason_raw).ok_or_else(|| {
        CoreError::Internal(format!("invalid provider hold reason: {reason_raw}"))
    })?;
    Ok(CrewProviderHold {
        id,
        project_id,
        provider,
        model,
        reason,
        held_until,
        created_at,
        cleared_at,
    })
}

fn policy_from_row(row: &rusqlite::Row<'_>) -> Result<CrewFallbackPolicy> {
    let project_id: String = row.get(0)?;
    let bot_id: String = row.get(1)?;
    let mode_raw: String = row.get(2)?;
    let ordered_targets_json: String = row.get(3)?;
    let require_capability_parity_int: i64 = row.get(4)?;
    let updated_by: String = row.get(5)?;
    let updated_at: String = row.get(6)?;

    let mode = FallbackPolicyMode::parse_str(&mode_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid fallback policy mode: {mode_raw}")))?;
    let ordered_targets: Vec<FallbackTarget> = serde_json::from_str(&ordered_targets_json)
        .map_err(|error| CoreError::Internal(format!("invalid ordered_targets json: {error}")))?;

    Ok(CrewFallbackPolicy {
        project_id,
        bot_id,
        mode,
        ordered_targets,
        require_capability_parity: require_capability_parity_int != 0,
        updated_by,
        updated_at,
    })
}

fn load_checkpoint(
    conn: &Connection,
    project_id: &str,
    checkpoint_id: &str,
) -> Result<CrewWorkerCheckpoint> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, run_id, bot_id, thread_id, objective,
                completed_steps_json, changed_files_json, assumptions_json,
                remaining_tasks_json, verified_evidence_json, checkpoint_ref,
                replay_safety, interruption_reason, status, created_at, updated_at
         FROM crew_worker_checkpoints
         WHERE project_id = ?1 AND id = ?2",
    )?;
    let mut rows = stmt.query(params![project_id, checkpoint_id])?;
    let Some(row) = rows.next()? else {
        return Err(CoreError::NotFound("checkpoint".into()));
    };
    checkpoint_from_row(row)
}

impl Store {
    /// Runs `PRAGMA quick_check(1)` on the SQLite database to verify structural integrity.
    pub fn quick_health_check(&self) -> Result<()> {
        let conn = self.reader();
        let status: String = conn.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
        if status.eq_ignore_ascii_case("ok") {
            Ok(())
        } else {
            Err(CoreError::Internal(format!(
                "SQLite integrity check failed: {status}"
            )))
        }
    }

    pub fn list_crew_worker_checkpoints(
        &self,
        project_id: &str,
    ) -> Result<Vec<CrewWorkerCheckpoint>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, run_id, bot_id, thread_id, objective,
                    completed_steps_json, changed_files_json, assumptions_json,
                    remaining_tasks_json, verified_evidence_json, checkpoint_ref,
                    replay_safety, interruption_reason, status, created_at, updated_at
             FROM crew_worker_checkpoints
             WHERE project_id = ?1
             ORDER BY updated_at DESC, id DESC
             LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![project_id, MAX_CHECKPOINTS_PER_PROJECT as i64])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(checkpoint_from_row(row)?);
        }
        Ok(out)
    }

    pub fn get_crew_worker_checkpoint(
        &self,
        project_id: &str,
        checkpoint_id: &str,
    ) -> Result<CrewWorkerCheckpoint> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        load_checkpoint(&conn, project_id, checkpoint_id)
    }

    pub fn save_crew_worker_checkpoint(
        &self,
        project_id: &str,
        req: &SaveCheckpointRequest,
        actor: &str,
    ) -> Result<CrewWorkerCheckpoint> {
        let id = new_id();
        let stamp = now();
        let status = req.status.unwrap_or(CheckpointStatus::Active);
        let completed_steps_json = serde_json::to_string(&req.completed_steps)?;
        let changed_files_json = serde_json::to_string(&req.changed_files)?;
        let assumptions_json = serde_json::to_string(&req.assumptions)?;
        let remaining_tasks_json = serde_json::to_string(&req.remaining_tasks)?;
        let verified_evidence_json = serde_json::to_string(&req.verified_evidence)?;

        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            audit(
                tx,
                project_id,
                "checkpoint_saved",
                actor,
                req.thread_id.clone(),
                Some(req.run_id.clone()),
                json!({
                    "checkpointId": id,
                    "botId": req.bot_id,
                    "replaySafety": req.replay_safety.as_str(),
                    "status": status.as_str(),
                    "completedStepsCount": req.completed_steps.len(),
                    "changedFilesCount": req.changed_files.len(),
                    "remainingTasksCount": req.remaining_tasks.len(),
                }),
            )?;
            tx.execute(
                "INSERT INTO crew_worker_checkpoints (
                    id, project_id, run_id, bot_id, thread_id, objective,
                    completed_steps_json, changed_files_json, assumptions_json,
                    remaining_tasks_json, verified_evidence_json, checkpoint_ref,
                    replay_safety, interruption_reason, status, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)",
                params![
                    id,
                    project_id,
                    req.run_id,
                    req.bot_id,
                    req.thread_id,
                    req.objective,
                    completed_steps_json,
                    changed_files_json,
                    assumptions_json,
                    remaining_tasks_json,
                    verified_evidence_json,
                    req.checkpoint_ref,
                    req.replay_safety.as_str(),
                    req.interruption_reason,
                    status.as_str(),
                    stamp,
                ],
            )?;
            load_checkpoint(tx, project_id, &id)
        })
    }

    pub fn transition_crew_worker_checkpoint(
        &self,
        project_id: &str,
        checkpoint_id: &str,
        next_status: CheckpointStatus,
        action_name: &str,
        actor: &str,
    ) -> Result<CrewWorkerCheckpoint> {
        let stamp = now();
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let current = load_checkpoint(tx, project_id, checkpoint_id)?;
            match (current.status, next_status) {
                (CheckpointStatus::Completed, _) => {
                    return Err(CoreError::Invalid(
                        "A completed checkpoint cannot change status.".into(),
                    ));
                }
                (CheckpointStatus::Abandoned, CheckpointStatus::Resumed) => {
                    return Err(CoreError::Invalid(
                        "An abandoned checkpoint cannot be resumed.".into(),
                    ));
                }
                (same, target) if same == target => {
                    return Ok(current);
                }
                _ => {}
            }
            audit(
                tx,
                project_id,
                action_name,
                actor,
                current.thread_id.clone(),
                Some(current.run_id.clone()),
                json!({
                    "checkpointId": checkpoint_id,
                    "botId": current.bot_id,
                    "fromStatus": current.status.as_str(),
                    "toStatus": next_status.as_str(),
                }),
            )?;
            tx.execute(
                "UPDATE crew_worker_checkpoints
                 SET status = ?1, updated_at = ?2
                 WHERE project_id = ?3 AND id = ?4",
                params![next_status.as_str(), stamp, project_id, checkpoint_id],
            )?;
            load_checkpoint(tx, project_id, checkpoint_id)
        })
    }

    pub fn record_crew_provider_hold(
        &self,
        project_id: &str,
        provider: &str,
        model: &str,
        reason: ProviderHoldReason,
        held_until: &str,
        actor: &str,
    ) -> Result<CrewProviderHold> {
        if parse_time(held_until).is_none() {
            return Err(CoreError::Invalid(
                "heldUntil must be a valid RFC 3339 timestamp.".into(),
            ));
        }
        let id = new_id();
        let stamp = now();
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            audit(
                tx,
                project_id,
                "hold_recorded",
                actor,
                None,
                None,
                json!({
                    "holdId": id,
                    "provider": provider,
                    "model": model,
                    "reason": reason.as_str(),
                    "heldUntil": held_until,
                }),
            )?;
            tx.execute(
                "INSERT INTO crew_provider_holds (
                    id, project_id, provider, model, reason, held_until, created_at, cleared_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
                params![
                    id,
                    project_id,
                    provider,
                    model,
                    reason.as_str(),
                    held_until,
                    stamp,
                ],
            )?;
            Ok(CrewProviderHold {
                id,
                project_id: project_id.to_owned(),
                provider: provider.to_owned(),
                model: model.to_owned(),
                reason,
                held_until: held_until.to_owned(),
                created_at: stamp,
                cleared_at: None,
            })
        })
    }

    pub fn clear_crew_provider_hold(
        &self,
        project_id: &str,
        hold_id: &str,
        actor: &str,
    ) -> Result<CrewProviderHold> {
        let stamp = now();
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            let mut stmt = tx.prepare(
                "SELECT id, project_id, provider, model, reason, held_until, created_at, cleared_at
                 FROM crew_provider_holds
                 WHERE project_id = ?1 AND id = ?2",
            )?;
            let mut rows = stmt.query(params![project_id, hold_id])?;
            let Some(row) = rows.next()? else {
                return Err(CoreError::NotFound("provider_hold".into()));
            };
            let mut hold = hold_from_row(row)?;
            drop(rows);
            drop(stmt);

            if hold.cleared_at.is_some() {
                return Ok(hold);
            }
            audit(
                tx,
                project_id,
                "hold_cleared",
                actor,
                None,
                None,
                json!({
                    "holdId": hold.id,
                    "provider": hold.provider,
                    "model": hold.model,
                    "reason": hold.reason.as_str(),
                }),
            )?;
            tx.execute(
                "UPDATE crew_provider_holds
                 SET cleared_at = ?1
                 WHERE project_id = ?2 AND id = ?3",
                params![stamp, project_id, hold_id],
            )?;
            hold.cleared_at = Some(stamp);
            Ok(hold)
        })
    }

    /// Returns active (un-cleared and un-expired as of `as_of_unix`) provider holds for a project.
    pub fn list_active_crew_provider_holds(
        &self,
        project_id: &str,
        as_of_unix: Option<i64>,
    ) -> Result<Vec<CrewProviderHold>> {
        let now_unix = as_of_unix.unwrap_or_else(unix_now);
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, provider, model, reason, held_until, created_at, cleared_at
             FROM crew_provider_holds
             WHERE project_id = ?1 AND cleared_at IS NULL
             ORDER BY held_until DESC, id DESC
             LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![project_id, MAX_HOLDS_PER_PROJECT as i64])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let hold = hold_from_row(row)?;
            if parse_time(&hold.held_until).is_some_and(|until| until > now_unix) {
                out.push(hold);
            }
        }
        out.reverse();
        Ok(out)
    }

    pub fn set_crew_fallback_policy(
        &self,
        project_id: &str,
        req: &SetFallbackPolicyRequest,
        actor: &str,
    ) -> Result<CrewFallbackPolicy> {
        let stamp = now();
        let ordered_targets_json = serde_json::to_string(&req.ordered_targets)?;
        let parity_int: i64 = i64::from(req.require_capability_parity);
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            audit(
                tx,
                project_id,
                "policy_saved",
                actor,
                None,
                None,
                json!({
                    "botId": req.bot_id,
                    "mode": req.mode.as_str(),
                    "targetCount": req.ordered_targets.len(),
                    "requireCapabilityParity": req.require_capability_parity,
                }),
            )?;
            tx.execute(
                "INSERT INTO crew_fallback_policies (
                    project_id, bot_id, mode, ordered_targets_json,
                    require_capability_parity, updated_by, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(project_id, bot_id) DO UPDATE SET
                    mode = excluded.mode,
                    ordered_targets_json = excluded.ordered_targets_json,
                    require_capability_parity = excluded.require_capability_parity,
                    updated_by = excluded.updated_by,
                    updated_at = excluded.updated_at",
                params![
                    project_id,
                    req.bot_id,
                    req.mode.as_str(),
                    ordered_targets_json,
                    parity_int,
                    actor,
                    stamp,
                ],
            )?;
            Ok(CrewFallbackPolicy {
                project_id: project_id.to_owned(),
                bot_id: req.bot_id.clone(),
                mode: req.mode,
                ordered_targets: req.ordered_targets.clone(),
                require_capability_parity: req.require_capability_parity,
                updated_by: actor.to_owned(),
                updated_at: stamp,
            })
        })
    }

    pub fn get_crew_fallback_policy(
        &self,
        project_id: &str,
        bot_id: &str,
    ) -> Result<Option<CrewFallbackPolicy>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT project_id, bot_id, mode, ordered_targets_json,
                    require_capability_parity, updated_by, updated_at
             FROM crew_fallback_policies
             WHERE project_id = ?1 AND bot_id = ?2",
        )?;
        let mut rows = stmt.query(params![project_id, bot_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(policy_from_row(row)?))
    }

    pub fn list_crew_fallback_policies(&self, project_id: &str) -> Result<Vec<CrewFallbackPolicy>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT project_id, bot_id, mode, ordered_targets_json,
                    require_capability_parity, updated_by, updated_at
             FROM crew_fallback_policies
             WHERE project_id = ?1
             ORDER BY bot_id ASC
             LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![project_id, MAX_HOLDS_PER_PROJECT as i64])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(policy_from_row(row)?);
        }
        Ok(out)
    }

    pub fn record_authorized_fallback_audit(
        &self,
        project_id: &str,
        bot_id: &str,
        thread_id: Option<String>,
        run_id: Option<String>,
        target: &FallbackTarget,
        interruption_reason: Option<ProviderHoldReason>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;
            audit(
                tx,
                project_id,
                "fallback_authorized",
                "core",
                thread_id,
                run_id,
                json!({
                    "botId": bot_id,
                    "provider": target.provider,
                    "model": target.model,
                    "effort": target.effort,
                    "interruptionReason": interruption_reason.map(ProviderHoldReason::as_str),
                }),
            )
        })
    }
}
