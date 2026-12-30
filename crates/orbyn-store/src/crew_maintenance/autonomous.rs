//! Durable Autonomous Engineering Maintenance policies and deduplicated jobs.
//! Every project-scoped mutation verifies project trust and writes an audit row first.

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceJob, AutonomousMaintenancePolicy, AutonomousWorkflow,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

use super::{audit, check_trusted_conn};
use crate::error::{CoreError, Result};
use crate::{Store, parse_wire, wire_name};

const MAX_MAINTENANCE_JOBS: i64 = 500;
const JOB_COLUMNS: &str = "job_key, project_id, workflow, source_revision, trigger_origin, \
    parent_job_key, feature_key, status, provisional_only, had_external_side_effect, \
    receipt_confirmed, spent_time_secs, spent_cost_cents, summary, escalation_reason, \
    created_at, updated_at";

fn job_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AutonomousMaintenanceJob> {
    let spent_time: i64 = row.get(11)?;
    let spent_cost: i64 = row.get(12)?;
    Ok(AutonomousMaintenanceJob {
        job_key: row.get(0)?,
        project_id: row.get(1)?,
        workflow: parse_wire(2, row.get(2)?)?,
        source_revision: row.get(3)?,
        trigger_origin: row.get(4)?,
        parent_job_key: row.get(5)?,
        feature_key: row.get(6)?,
        status: parse_wire(7, row.get(7)?)?,
        provisional_only: row.get::<_, i64>(8)? != 0,
        had_external_side_effect: row.get::<_, i64>(9)? != 0,
        receipt_confirmed: row.get::<_, i64>(10)? != 0,
        spent_time_secs: u32::try_from(spent_time.max(0)).unwrap_or(u32::MAX),
        spent_cost_cents: u32::try_from(spent_cost.max(0)).unwrap_or(u32::MAX),
        summary: row.get(13)?,
        escalation_reason: row.get(14)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
    })
}

fn fetch_job(
    conn: &Connection,
    project_id: &str,
    job_key: &str,
) -> Result<Option<AutonomousMaintenanceJob>> {
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM crew_maintenance_jobs WHERE project_id = ?1 AND job_key = ?2"
    );
    Ok(conn
        .query_row(&sql, params![project_id, job_key], job_from_row)
        .optional()?)
}

impl Store {
    pub fn upsert_maintenance_policy(
        &self,
        project_id: &str,
        policy: &AutonomousMaintenancePolicy,
        actor: &str,
    ) -> Result<AutonomousMaintenancePolicy> {
        if policy.project_id != project_id {
            return Err(CoreError::Invalid(
                "maintenance policy project_id mismatch".into(),
            ));
        }
        let policy_json = serde_json::to_string(policy)?;
        let mode = wire_name(policy.mode)?;
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            audit(
                tx,
                project_id,
                "upsert_policy",
                actor,
                json!({ "policyVersion": policy.policy_version, "mode": mode, "paused": policy.paused, "revoked": policy.revoked }),
            )?;
            tx.execute(
                "INSERT INTO crew_maintenance_policies (
                    project_id, policy_json, policy_version, updated_by, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(project_id) DO UPDATE SET
                    policy_json = excluded.policy_json,
                    policy_version = excluded.policy_version,
                    updated_by = excluded.updated_by,
                    updated_at = excluded.updated_at",
                params![project_id, policy_json, policy.policy_version, actor, policy.updated_at],
            )?;
            Ok(policy.clone())
        })
    }

    /// Retire one interrupted attempt. A person's receipt is not a verified check.
    pub fn resolve_maintenance_effect(
        &self,
        previous: &AutonomousMaintenancePolicy,
        job_key: &str,
        discard: bool,
        policy_version: &str,
        updated_at: &str,
    ) -> Result<AutonomousMaintenancePolicy> {
        let project_id = &previous.project_id;
        let mut policy = previous.clone();
        if discard {
            policy.revoked = true;
        } else {
            policy.paused = false;
        }
        policy.policy_version = policy_version.into();
        policy.updated_at = updated_at.into();
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            let raw: Option<String> = tx.query_row(
                "SELECT policy_json FROM crew_maintenance_policies WHERE project_id = ?1",
                [project_id], |row| row.get(0),
            ).optional()?;
            let current = raw.as_deref().map(serde_json::from_str::<AutonomousMaintenancePolicy>).transpose()?;
            if current.as_ref() != Some(previous) {
                return Err(CoreError::Invalid("maintenance policy changed, refresh before resolving".into()));
            }
            audit(tx, project_id, "resolve_interrupted_effect", "person",
                json!({"jobKey": job_key, "receiptConfirmed": !discard, "policyVersion": policy_version, "revoked": policy.revoked}))?;
            let summary = if discard {
                "Interrupted attempt discarded by person, effect unconfirmed"
            } else {
                "Prior effect confirmed by person, interrupted attempt retired without verification"
            };
            let changed = tx.execute(
                "UPDATE crew_maintenance_jobs
                 SET status = 'cancelled', receipt_confirmed = ?3, summary = ?4 || ' · ' || summary,
                     escalation_reason = NULL, updated_at = ?5
                 WHERE project_id = ?1 AND job_key = ?2 AND status = 'paused_uncertain_effect'
                     AND had_external_side_effect = 1 AND receipt_confirmed = 0",
                params![project_id, job_key, !discard, summary, updated_at],
            )?;
            if changed != 1 {
                return Err(CoreError::Invalid("job has no uncertain effect to resolve".into()));
            }
            tx.execute(
                "UPDATE crew_maintenance_policies SET policy_json = ?2, policy_version = ?3,
                     updated_by = 'person', updated_at = ?4 WHERE project_id = ?1",
                params![project_id, serde_json::to_string(&policy)?, policy_version, updated_at],
            )?;
            if discard {
                tx.execute(
                    "UPDATE crew_maintenance_jobs SET status = 'cancelled',
                         escalation_reason = 'revoked by person', updated_at = ?2
                     WHERE project_id = ?1 AND status IN ('queued', 'running', 'deferred')",
                    params![project_id, updated_at],
                )?;
            }
            Ok(policy)
        })
    }

    pub fn get_maintenance_policy(
        &self,
        project_id: &str,
    ) -> Result<Option<AutonomousMaintenancePolicy>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT policy_json FROM crew_maintenance_policies WHERE project_id = ?1",
                [project_id],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|text| {
            serde_json::from_str(&text).map_err(|err| {
                CoreError::Internal(format!("invalid maintenance policy json: {err}"))
            })
        })
        .transpose()
    }

    /// Atomically inserts a durable maintenance job or returns the existing row for `job_key`.
    pub fn insert_or_coalesce_maintenance_job(
        &self,
        job: &AutonomousMaintenanceJob,
    ) -> Result<(AutonomousMaintenanceJob, bool)> {
        let workflow = wire_name(job.workflow)?;
        let status = wire_name(job.status)?;
        let select_sql =
            format!("SELECT {JOB_COLUMNS} FROM crew_maintenance_jobs WHERE job_key = ?1");
        self.commit(|tx, _| {
            check_trusted_conn(tx, &job.project_id)?;
            if let Some(existing) = tx
                .query_row(&select_sql, [&job.job_key], job_from_row)
                .optional()?
            {
                if existing.project_id != job.project_id {
                    return Err(CoreError::Invalid(
                        "maintenance job_key belongs to another project".into(),
                    ));
                }
                return Ok((existing, false));
            }
            audit(
                tx,
                &job.project_id,
                "admit_job",
                "crew",
                json!({ "jobKey": job.job_key, "workflow": workflow, "status": status, "provisionalOnly": job.provisional_only }),
            )?;
            tx.execute(
                "INSERT INTO crew_maintenance_jobs (
                    job_key, project_id, workflow, source_revision, trigger_origin,
                    parent_job_key, feature_key, status, provisional_only,
                    had_external_side_effect, receipt_confirmed, spent_time_secs,
                    spent_cost_cents, summary, escalation_reason, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    job.job_key, job.project_id, workflow, job.source_revision, job.trigger_origin,
                    job.parent_job_key, job.feature_key, status, i64::from(job.provisional_only),
                    i64::from(job.had_external_side_effect), i64::from(job.receipt_confirmed),
                    i64::from(job.spent_time_secs), i64::from(job.spent_cost_cents),
                    job.summary, job.escalation_reason, job.created_at, job.updated_at,
                ],
            )?;
            Ok((job.clone(), true))
        })
    }

    pub fn list_maintenance_jobs(&self, project_id: &str) -> Result<Vec<AutonomousMaintenanceJob>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let sql = format!(
            "SELECT {JOB_COLUMNS} FROM crew_maintenance_jobs
             WHERE project_id = ?1 ORDER BY updated_at DESC, job_key DESC LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![project_id, MAX_MAINTENANCE_JOBS], job_from_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Compare the queued snapshot and live policy in the same write transaction.
    /// An obsolete worker never overwrites a cancellation or claims another worker's run.
    pub fn transition_pending_maintenance_job(
        &self,
        job: &AutonomousMaintenanceJob,
        policy_version: &str,
        next: AutonomousJobStatus,
        summary: &str,
        reason: Option<&str>,
        now_unix: i64,
    ) -> Result<bool> {
        use AutonomousJobStatus as Status;
        use orbyn_contracts::AutonomousMaintenanceMode as Mode;
        if !matches!(job.status, Status::Queued | Status::Deferred)
            || !matches!(
                next,
                Status::Running | Status::Deferred | Status::Blocked | Status::Escalated
            )
            || job.provisional_only
        {
            return Ok(false);
        }
        self.commit(|tx, _| {
            let id = &job.project_id;
            check_trusted_conn(tx, id)?;
            let raw: Option<String> = tx.query_row(
                "SELECT policy_json FROM crew_maintenance_policies WHERE project_id = ?1 AND policy_version = ?2",
                params![id, policy_version], |row| row.get(0)
            ).optional()?;
            let Some(raw) = raw else {return Ok(false)};
            let policy: AutonomousMaintenancePolicy = serde_json::from_str(&raw)?;
            if policy.paused || policy.revoked || policy.mode == Mode::Off
                || !policy.enabled_workflows.contains(&job.workflow)
                || (job.trigger_origin == "scheduled_revalidation" && policy.mode != Mode::Continuous)
                || fetch_job(tx, id, &job.job_key)?.as_ref() != Some(job)
            {
                return Ok(false);
            }
            let repair = next == Status::Running
                && job.workflow == AutonomousWorkflow::Counterexamples
                && job.trigger_origin == "reproducible_regression";
            if repair && !matches!(policy.mode, Mode::Autonomous | Mode::Continuous) {
                return Ok(false);
            }
            if next == Status::Running {
                let hour = now_unix.div_euclid(3600).rem_euclid(24) as u8;
                if let Some((start, end)) = policy.quiet_hours_start.zip(policy.quiet_hours_end)
                    && ((start < end && (start..end).contains(&hour))
                        || (start > end && (hour >= start || hour < end)))
                {
                    return Ok(false);
                }
                let mut holds = tx.prepare("SELECT held_until FROM crew_provider_holds
                    WHERE project_id = ?1 AND cleared_at IS NULL")?;
                let mut rows = holds.query([id])?;
                while let Some(row) = rows.next()? {
                    let until: String = row.get(0)?;
                    if crate::util::parse_time(&until).is_none_or(|end| end > now_unix) {
                        return Ok(false);
                    }
                }
                let (active, seconds, cost): (i64,i64,i64) = tx.query_row(
                    "SELECT SUM(status='running'), SUM(spent_time_secs), SUM(spent_cost_cents)
                     FROM crew_maintenance_jobs WHERE project_id = ?1", [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                )?;
                if active >= i64::from(policy.max_concurrency)
                    || seconds >= i64::from(policy.time_budget_secs)
                    || cost >= i64::from(policy.cost_budget_cents)
                {
                    return Ok(false);
                }
            }
            let status = wire_name(next)?;
            audit(tx, id, "update_job", "crew", json!({
                "jobKey": job.job_key, "status": status, "previousStatus": wire_name(job.status)?,
                "policyVersion": policy_version
            }))?;
            Ok(tx.execute(
                "UPDATE crew_maintenance_jobs SET status=?1, summary=?2, escalation_reason=?3, updated_at=?4,
                     had_external_side_effect=MAX(had_external_side_effect, ?8),
                     spent_time_secs=spent_time_secs+?8, spent_cost_cents=spent_cost_cents+?8
                 WHERE project_id=?5 AND job_key=?6 AND status=?7 AND provisional_only=0",
                params![status, summary, reason, crate::util::now(), id, job.job_key, wire_name(job.status)?, i64::from(repair)],
            )? == 1)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_maintenance_job_state(
        &self,
        project_id: &str,
        job_key: &str,
        status: AutonomousJobStatus,
        had_external_side_effect: bool,
        receipt_confirmed: bool,
        spent_time_secs: u32,
        spent_cost_cents: u32,
        summary: &str,
        escalation_reason: Option<&str>,
        updated_at: &str,
    ) -> Result<AutonomousMaintenanceJob> {
        let status_str = wire_name(status)?;
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            let current = fetch_job(tx, project_id, job_key)?
                .ok_or_else(|| CoreError::NotFound("maintenance_job".into()))?;
            if matches!(current.status, AutonomousJobStatus::PausedUncertainEffect | AutonomousJobStatus::Cancelled) {
                return Err(CoreError::Invalid("job is awaiting reconciliation or retired".into()));
            }
            audit(
                tx,
                project_id,
                "update_job",
                "crew",
                json!({ "jobKey": job_key, "previousStatus": wire_name(current.status)?, "status": status_str, "hadExternalSideEffect": had_external_side_effect, "receiptConfirmed": receipt_confirmed }),
            )?;
            tx.execute(
                "UPDATE crew_maintenance_jobs
                 SET status = ?1,
                     had_external_side_effect = MAX(had_external_side_effect, ?2),
                     receipt_confirmed = MAX(receipt_confirmed, ?3),
                     spent_time_secs = ?4, spent_cost_cents = ?5, summary = ?6,
                     escalation_reason = ?7, updated_at = ?8
                 WHERE project_id = ?9 AND job_key = ?10",
                params![
                    status_str, i64::from(had_external_side_effect), i64::from(receipt_confirmed),
                    i64::from(spent_time_secs), i64::from(spent_cost_cents), summary,
                    escalation_reason, updated_at, project_id, job_key,
                ],
            )?;
            fetch_job(tx, project_id, job_key)?
                .ok_or_else(|| CoreError::NotFound("maintenance_job".into()))
        })
    }

    /// Atomically settles a maintenance job by adding elapsed spend and never overwriting `Cancelled`.
    #[allow(clippy::too_many_arguments)]
    pub fn settle_maintenance_job(
        &self,
        project_id: &str,
        job_key: &str,
        status: AutonomousJobStatus,
        receipt_confirmed: bool,
        add_time_secs: u32,
        add_cost_cents: u32,
        summary: &str,
        escalation_reason: Option<&str>,
        updated_at: &str,
    ) -> Result<AutonomousMaintenanceJob> {
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            let current = fetch_job(tx, project_id, job_key)?
                .ok_or_else(|| CoreError::NotFound("maintenance_job".into()))?;
            if current.status == AutonomousJobStatus::PausedUncertainEffect {
                return Err(CoreError::Invalid("job is awaiting reconciliation".into()));
            }
            let cancelled = current.status == AutonomousJobStatus::Cancelled;
            let next_status = if cancelled {
                AutonomousJobStatus::Cancelled
            } else {
                status
            };
            let next_receipt = if cancelled { current.receipt_confirmed } else { receipt_confirmed };
            let next_sum = if cancelled { &current.summary } else { summary };
            let next_esc = if cancelled {
                current.escalation_reason.as_deref()
            } else {
                escalation_reason
            };
            let status_str = wire_name(next_status)?;
            let total_secs = current.spent_time_secs.saturating_add(add_time_secs);
            let total_cost = current.spent_cost_cents.saturating_add(add_cost_cents);
            audit(
                tx,
                project_id,
                "settle_job",
                "crew",
                json!({ "jobKey": job_key, "previousStatus": wire_name(current.status)?, "status": status_str, "receiptConfirmed": next_receipt }),
            )?;
            tx.execute(
                "UPDATE crew_maintenance_jobs
                 SET status = ?1,
                     receipt_confirmed = CASE WHEN ?2 THEN 1 ELSE 0 END,
                     spent_time_secs = ?3, spent_cost_cents = ?4, summary = ?5,
                     escalation_reason = ?6, updated_at = ?7
                 WHERE project_id = ?8 AND job_key = ?9",
                params![
                    status_str, next_receipt, i64::from(total_secs), i64::from(total_cost),
                    next_sum, next_esc, updated_at, project_id, job_key,
                ],
            )?;
            fetch_job(tx, project_id, job_key)?
                .ok_or_else(|| CoreError::NotFound("maintenance_job".into()))
        })
    }

    pub fn cancel_active_maintenance_jobs(
        &self,
        project_id: &str,
        reason: &str,
        updated_at: &str,
    ) -> Result<usize> {
        let esc = (!reason.trim().is_empty()).then_some(reason);
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            audit(
                tx,
                project_id,
                "cancel_active_jobs",
                "person",
                json!({ "reason": reason }),
            )?;
            Ok(tx.execute(
                "UPDATE crew_maintenance_jobs
                 SET status = 'cancelled',
                     escalation_reason = COALESCE(?1, escalation_reason),
                     updated_at = ?2
                 WHERE project_id = ?3 AND status IN ('queued', 'running', 'deferred')",
                params![esc, updated_at, project_id],
            )?)
        })
    }

    /// Reconciles interrupted `running` jobs across restarts based on external side-effect receipts.
    pub fn reconcile_maintenance_jobs_on_startup(&self, updated_at: &str) -> Result<usize> {
        self.commit(|tx, _| {
            let run = |sql: &str| tx.execute(sql, params![updated_at]);
            let paused = run(
                "UPDATE crew_maintenance_jobs
                 SET status = 'paused_uncertain_effect',
                     escalation_reason = COALESCE(escalation_reason, 'interrupted with unconfirmed external side effect'),
                     updated_at = ?1
                 WHERE status = 'running' AND had_external_side_effect = 1 AND receipt_confirmed = 0",
            )?;
            let queued = run(
                "UPDATE crew_maintenance_jobs
                 SET status = 'queued', updated_at = ?1
                 WHERE status = 'running' AND had_external_side_effect = 0 AND receipt_confirmed = 0",
            )?;
            let completed = run(
                "UPDATE crew_maintenance_jobs
                 SET status = 'completed', updated_at = ?1
                 WHERE status = 'running' AND receipt_confirmed = 1",
            )?;
            let total = paused + queued + completed;
            if total > 0 {
                let d = json!({ "pausedUncertainEffect": paused, "requeued": queued, "completed": completed });
                audit(tx, "*", "reconcile_startup", "crew", d)?;
            }
            Ok(total)
        })
    }

    /// Counts durable autonomous repair attempts (only repair-attempt jobs carry `feature_key`
    /// with `provisional_only = 0`) for `(project_id, workflow, feature_key, source_revision)`.
    pub fn count_autonomous_repairs_for_feature_rev(
        &self,
        project_id: &str,
        workflow: AutonomousWorkflow,
        feature_key: &str,
        source_revision: &str,
    ) -> Result<u32> {
        let wf = wire_name(workflow)?;
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM crew_maintenance_jobs
             WHERE project_id = ?1 AND workflow = ?4 AND feature_key = ?2 AND source_revision = ?3
               AND provisional_only = 0
               AND (
                 status IN ('queued', 'running', 'completed', 'paused_uncertain_effect')
                 OR (status IN ('escalated', 'cancelled', 'blocked')
                     AND (had_external_side_effect = 1 OR spent_time_secs > 0 OR spent_cost_cents > 0))
               )",
            params![project_id, feature_key, source_revision, wf],
            |row| row.get(0),
        )?;
        Ok(u32::try_from(count.max(0)).unwrap_or(u32::MAX))
    }
}
