//! Durable state for Parallel Reality Testing runs and isolated candidates (Phase 5).
//! Every mutation verifies project trust and writes an append-only audit row BEFORE mutating.

use std::collections::BTreeMap;

use orbyn_contracts::{
    CrewRealityCandidate, CrewRealityRun, RealityCandidateStatus, RealityEvaluationCriteria,
    RealityRunStatus,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};

const MAX_RUNS_PER_PROJECT: usize = 200;
const MAX_CANDIDATES_PER_RUN: usize = 32;

fn is_terminal_run(status: RealityRunStatus) -> bool {
    matches!(
        status,
        RealityRunStatus::Compared
            | RealityRunStatus::NoWinner
            | RealityRunStatus::Inconclusive
            | RealityRunStatus::Cancelled
    )
}

/// Spec for inserting a candidate row alongside a new reality run.
pub struct NewRealityCandidate<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub worktree_branch: &'a str,
    pub worktree_path: Option<&'a str>,
}

/// Parameters for creating a new parallel reality run.
pub struct CreateRealityRunParams<'a> {
    pub id: &'a str,
    pub project_id: &'a str,
    pub title: &'a str,
    pub requirement: &'a str,
    pub base_revision: &'a str,
    pub fixture_digest: &'a str,
    pub criteria: &'a RealityEvaluationCriteria,
    pub time_budget_secs: u32,
    pub spend_budget_cents: u32,
    pub created_by: &'a str,
    pub now_ts: &'a str,
    pub candidates: &'a [NewRealityCandidate<'a>],
}

/// Parameters for recording a single candidate's evaluation results.
pub struct RecordCandidateEvaluationParams<'a> {
    pub project_id: &'a str,
    pub run_id: &'a str,
    pub candidate_id: &'a str,
    pub base_revision: &'a str,
    pub fixture_digest: &'a str,
    pub status: RealityCandidateStatus,
    pub functional_passed: bool,
    pub existing_tests_passed: bool,
    pub latency_p95_ms: Option<u32>,
    pub memory_peak_mb: Option<u32>,
    pub migration_compatible: bool,
    pub offline_compatible: bool,
    pub accessibility_passed: bool,
    pub security_passed: bool,
    pub evidence_uri: Option<&'a str>,
    pub metrics: &'a BTreeMap<String, f64>,
    pub actor: &'a str,
    pub now_ts: &'a str,
}

/// Parameters for persisting a deterministic comparison outcome on a reality run.
pub struct FinalizeRealityComparisonParams<'a> {
    pub project_id: &'a str,
    pub run_id: &'a str,
    pub actor: &'a str,
    pub now_ts: &'a str,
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
            action: format!("crew.reality.{action}"),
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

fn candidate_from_row(row: &rusqlite::Row<'_>) -> Result<CrewRealityCandidate> {
    let id: String = row.get(0)?;
    let run_id: String = row.get(1)?;
    let project_id: String = row.get(2)?;
    let label: String = row.get(3)?;
    let worktree_branch: String = row.get(4)?;
    let worktree_path: Option<String> = row.get(5)?;
    let status_raw: String = row.get(6)?;
    let functional_passed: i64 = row.get(7)?;
    let existing_tests_passed: i64 = row.get(8)?;
    let latency_p95_ms: Option<i64> = row.get(9)?;
    let memory_peak_mb: Option<i64> = row.get(10)?;
    let migration_compatible: i64 = row.get(11)?;
    let offline_compatible: i64 = row.get(12)?;
    let accessibility_passed: i64 = row.get(13)?;
    let security_passed: i64 = row.get(14)?;
    let evidence_uri: Option<String> = row.get(15)?;
    let metrics_raw: String = row.get(16)?;
    let created_at: String = row.get(17)?;
    let updated_at: String = row.get(18)?;

    let status = RealityCandidateStatus::parse_str(&status_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid candidate status: {status_raw}")))?;
    let metrics: BTreeMap<String, f64> = serde_json::from_str(&metrics_raw)
        .map_err(|e| CoreError::Internal(format!("invalid candidate metrics json: {e}")))?;
    let latency_p95_ms = latency_p95_ms
        .map(|v| u32::try_from(v).map_err(|_| CoreError::Internal(format!("invalid latency: {v}"))))
        .transpose()?;
    let memory_peak_mb = memory_peak_mb
        .map(|v| u32::try_from(v).map_err(|_| CoreError::Internal(format!("invalid memory: {v}"))))
        .transpose()?;

    Ok(CrewRealityCandidate {
        id,
        run_id,
        project_id,
        label,
        worktree_branch,
        worktree_path,
        status,
        functional_passed: functional_passed != 0,
        existing_tests_passed: existing_tests_passed != 0,
        latency_p95_ms,
        memory_peak_mb,
        migration_compatible: migration_compatible != 0,
        offline_compatible: offline_compatible != 0,
        accessibility_passed: accessibility_passed != 0,
        security_passed: security_passed != 0,
        evidence_uri,
        metrics,
        created_at,
        updated_at,
    })
}

fn load_candidates(
    conn: &Connection,
    project_id: &str,
    run_id: &str,
) -> Result<Vec<CrewRealityCandidate>> {
    let mut stmt = conn.prepare(
        "SELECT id, run_id, project_id, label, worktree_branch, worktree_path, status,
                functional_passed, existing_tests_passed, latency_p95_ms, memory_peak_mb,
                migration_compatible, offline_compatible, accessibility_passed, security_passed,
                evidence_uri, metrics_json, created_at, updated_at
         FROM crew_reality_candidates
         WHERE run_id = ?1 AND project_id = ?2
         ORDER BY id ASC
         LIMIT ?3",
    )?;
    let rows = stmt.query_map(
        params![run_id, project_id, MAX_CANDIDATES_PER_RUN as i64],
        |r| Ok(candidate_from_row(r)),
    )?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item??);
    }
    Ok(out)
}

fn run_from_row(
    row: &rusqlite::Row<'_>,
    candidates: Vec<CrewRealityCandidate>,
) -> Result<CrewRealityRun> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let title: String = row.get(2)?;
    let requirement: String = row.get(3)?;
    let base_revision: String = row.get(4)?;
    let fixture_digest: String = row.get(5)?;
    let criteria_raw: String = row.get(6)?;
    let time_budget_raw: i64 = row.get(7)?;
    let spend_budget_raw: i64 = row.get(8)?;
    let status_raw: String = row.get(9)?;
    let winning_candidate_id: Option<String> = row.get(10)?;
    let trade_off_summary: String = row.get(11)?;
    let created_by: String = row.get(12)?;
    let created_at: String = row.get(13)?;
    let updated_at: String = row.get(14)?;

    let criteria: RealityEvaluationCriteria = serde_json::from_str(&criteria_raw)
        .map_err(|e| CoreError::Internal(format!("invalid criteria json: {e}")))?;
    let status = RealityRunStatus::parse_str(&status_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid reality run status: {status_raw}")))?;
    let time_budget_secs = u32::try_from(time_budget_raw)
        .map_err(|_| CoreError::Internal(format!("invalid time_budget_secs: {time_budget_raw}")))?;
    let spend_budget_cents = u32::try_from(spend_budget_raw).map_err(|_| {
        CoreError::Internal(format!("invalid spend_budget_cents: {spend_budget_raw}"))
    })?;

    Ok(CrewRealityRun {
        id,
        project_id,
        title,
        requirement,
        base_revision,
        fixture_digest,
        criteria,
        time_budget_secs,
        spend_budget_cents,
        status,
        winning_candidate_id,
        trade_off_summary,
        created_by,
        created_at,
        updated_at,
        candidates,
    })
}

fn load_run(conn: &Connection, project_id: &str, run_id: &str) -> Result<CrewRealityRun> {
    let maybe = conn
        .query_row(
            "SELECT id, project_id, title, requirement, base_revision, fixture_digest,
                    criteria_json, time_budget_secs, spend_budget_cents, status,
                    winning_candidate_id, trade_off_summary, created_by, created_at, updated_at
             FROM crew_reality_runs
             WHERE id = ?1 AND project_id = ?2",
            params![run_id, project_id],
            |r| Ok(run_from_row(r, Vec::new())),
        )
        .optional()?;
    let mut run = match maybe {
        Some(res) => res?,
        None => return Err(CoreError::NotFound("reality_run".into())),
    };
    run.candidates = load_candidates(conn, project_id, run_id)?;
    Ok(run)
}

fn persist_comparison(
    tx: &Transaction<'_>,
    project_id: &str,
    run_id: &str,
    actor: &str,
    now_ts: &str,
    run: &CrewRealityRun,
) -> Result<CrewRealityRun> {
    let outcome = crate::crew::reality::evaluate::compare_candidates(run);
    audit(
        tx,
        project_id,
        "run_compared",
        actor,
        json!({
            "run_id": run_id,
            "status": outcome.status.as_str(),
            "winning_candidate_id": outcome.winning_candidate_id,
        }),
    )?;
    tx.execute(
        "UPDATE crew_reality_runs
         SET status = ?1, winning_candidate_id = ?2, trade_off_summary = ?3, updated_at = ?4
         WHERE id = ?5 AND project_id = ?6",
        params![
            outcome.status.as_str(),
            outcome.winning_candidate_id.as_deref(),
            outcome.trade_off_summary,
            now_ts,
            run_id,
            project_id,
        ],
    )?;
    load_run(tx, project_id, run_id)
}

impl Store {
    pub fn create_reality_run(&self, p: CreateRealityRunParams<'_>) -> Result<CrewRealityRun> {
        let criteria_json = serde_json::to_string(p.criteria)
            .map_err(|e| CoreError::Internal(format!("encode criteria json: {e}")))?;

        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;

            audit(
                tx,
                p.project_id,
                "run_created",
                p.created_by,
                json!({
                    "run_id": p.id,
                    "base_revision": p.base_revision,
                    "fixture_digest": p.fixture_digest,
                    "candidate_count": p.candidates.len(),
                    "time_budget_secs": p.time_budget_secs,
                    "spend_budget_cents": p.spend_budget_cents,
                }),
            )?;

            tx.execute(
                "INSERT INTO crew_reality_runs (
                    id, project_id, title, requirement, base_revision, fixture_digest,
                    criteria_json, time_budget_secs, spend_budget_cents, status,
                    winning_candidate_id, trade_off_summary, created_by, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'proposed', NULL, '', ?10, ?11, ?11)",
                params![
                    p.id,
                    p.project_id,
                    p.title,
                    p.requirement,
                    p.base_revision,
                    p.fixture_digest,
                    criteria_json,
                    i64::from(p.time_budget_secs),
                    i64::from(p.spend_budget_cents),
                    p.created_by,
                    p.now_ts,
                ],
            )?;

            for cand in p.candidates {
                tx.execute(
                    "INSERT INTO crew_reality_candidates (
                        id, run_id, project_id, label, worktree_branch, worktree_path, status,
                        functional_passed, existing_tests_passed, latency_p95_ms, memory_peak_mb,
                        migration_compatible, offline_compatible, accessibility_passed, security_passed,
                        evidence_uri, metrics_json, created_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, 'queued',
                        0, 0, NULL, NULL,
                        0, 0, 0, 0,
                        NULL, '{}', ?7, ?7
                    )",
                    params![
                        cand.id,
                        p.id,
                        p.project_id,
                        cand.label,
                        cand.worktree_branch,
                        cand.worktree_path,
                        p.now_ts,
                    ],
                )?;
            }

            load_run(tx, p.project_id, p.id)
        })
    }

    pub fn list_reality_runs(&self, project_id: &str) -> Result<Vec<CrewRealityRun>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT id
             FROM crew_reality_runs
             WHERE project_id = ?1
             ORDER BY updated_at DESC, id DESC
             LIMIT ?2",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![project_id, MAX_RUNS_PER_PROJECT as i64], |r| {
                r.get(0)
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut runs = Vec::with_capacity(ids.len());
        for run_id in ids {
            runs.push(load_run(&conn, project_id, &run_id)?);
        }
        Ok(runs)
    }

    pub fn get_reality_run(&self, project_id: &str, run_id: &str) -> Result<CrewRealityRun> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        load_run(&conn, project_id, run_id)
    }

    pub fn record_candidate_evaluation(
        &self,
        p: RecordCandidateEvaluationParams<'_>,
    ) -> Result<CrewRealityRun> {
        let metrics_json = serde_json::to_string(p.metrics)
            .map_err(|e| CoreError::Internal(format!("encode metrics json: {e}")))?;

        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;

            let run = load_run(tx, p.project_id, p.run_id)?;
            if is_terminal_run(run.status) {
                return Err(CoreError::Invalid(format!(
                    "cannot evaluate a finalized or cancelled reality run (status={})",
                    run.status.as_str()
                )));
            }
            if run.base_revision != p.base_revision || run.fixture_digest != p.fixture_digest {
                return Err(CoreError::Invalid(
                    "candidate evaluation must match the run's frozen baseRevision and fixtureDigest"
                        .into(),
                ));
            }
            if !run.candidates.iter().any(|c| c.id == p.candidate_id) {
                return Err(CoreError::NotFound("reality_candidate".into()));
            }

            audit(
                tx,
                p.project_id,
                "candidate_evaluated",
                p.actor,
                json!({
                    "run_id": p.run_id,
                    "candidate_id": p.candidate_id,
                    "status": p.status.as_str(),
                    "functional_passed": p.functional_passed,
                    "existing_tests_passed": p.existing_tests_passed,
                    "migration_compatible": p.migration_compatible,
                    "offline_compatible": p.offline_compatible,
                    "accessibility_passed": p.accessibility_passed,
                    "security_passed": p.security_passed,
                }),
            )?;

            tx.execute(
                "UPDATE crew_reality_candidates
                 SET status = ?1,
                     functional_passed = ?2,
                     existing_tests_passed = ?3,
                     latency_p95_ms = ?4,
                     memory_peak_mb = ?5,
                     migration_compatible = ?6,
                     offline_compatible = ?7,
                     accessibility_passed = ?8,
                     security_passed = ?9,
                     evidence_uri = ?10,
                     metrics_json = ?11,
                     updated_at = ?12
                 WHERE id = ?13 AND run_id = ?14 AND project_id = ?15",
                params![
                    p.status.as_str(),
                    i64::from(p.functional_passed),
                    i64::from(p.existing_tests_passed),
                    p.latency_p95_ms.map(i64::from),
                    p.memory_peak_mb.map(i64::from),
                    i64::from(p.migration_compatible),
                    i64::from(p.offline_compatible),
                    i64::from(p.accessibility_passed),
                    i64::from(p.security_passed),
                    p.evidence_uri,
                    metrics_json,
                    p.now_ts,
                    p.candidate_id,
                    p.run_id,
                    p.project_id,
                ],
            )?;

            let next_run_status = if run.status == RealityRunStatus::Proposed {
                RealityRunStatus::Running.as_str()
            } else {
                run.status.as_str()
            };
            tx.execute(
                "UPDATE crew_reality_runs
                 SET status = ?1, updated_at = ?2
                 WHERE id = ?3 AND project_id = ?4",
                params![next_run_status, p.now_ts, p.run_id, p.project_id],
            )?;

            let updated = load_run(tx, p.project_id, p.run_id)?;
            if updated.candidates.iter().all(|c| c.status.is_terminal()) {
                return persist_comparison(
                    tx,
                    p.project_id,
                    p.run_id,
                    p.actor,
                    p.now_ts,
                    &updated,
                );
            }
            Ok(updated)
        })
    }

    pub fn finalize_reality_comparison(
        &self,
        p: FinalizeRealityComparisonParams<'_>,
    ) -> Result<CrewRealityRun> {
        self.commit(|tx, _| {
            check_trusted(tx, p.project_id)?;

            let run = load_run(tx, p.project_id, p.run_id)?;
            if is_terminal_run(run.status) {
                return Err(CoreError::Invalid(format!(
                    "cannot finalize a finalized or cancelled reality run (status={})",
                    run.status.as_str()
                )));
            }

            persist_comparison(tx, p.project_id, p.run_id, p.actor, p.now_ts, &run)
        })
    }

    pub fn cancel_reality_run(
        &self,
        project_id: &str,
        run_id: &str,
        actor: &str,
        now_ts: &str,
    ) -> Result<CrewRealityRun> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let run = load_run(tx, project_id, run_id)?;
            if run.status == RealityRunStatus::Cancelled {
                return Ok(run);
            }

            audit(
                tx,
                project_id,
                "run_cancelled",
                actor,
                json!({
                    "run_id": run_id,
                    "previous_status": run.status.as_str(),
                }),
            )?;

            tx.execute(
                "UPDATE crew_reality_runs
                 SET status = 'cancelled',
                     winning_candidate_id = NULL,
                     trade_off_summary = 'Cancelled by person; isolated candidate branches preserved without merging.',
                     updated_at = ?1
                 WHERE id = ?2 AND project_id = ?3",
                params![now_ts, run_id, project_id],
            )?;

            tx.execute(
                "UPDATE crew_reality_candidates
                 SET status = 'cancelled', updated_at = ?1
                 WHERE run_id = ?2 AND project_id = ?3 AND status IN ('queued', 'running')",
                params![now_ts, run_id, project_id],
            )?;

            load_run(tx, project_id, run_id)
        })
    }
}
