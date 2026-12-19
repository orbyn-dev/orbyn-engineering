//! Counterexamples retention: bounded tables that cannot wedge a project.
//! Expired terminal rows are pruned inside the same transaction that makes room for a new row;
//! active findings, live runs, running comparisons and Reality-bound comparisons are never pruned.
use rusqlite::{OptionalExtension, Transaction, params};

use super::crew_counterexamples::audit;
use crate::error::{CoreError, Result};

pub(super) const MAX_SCENARIO_ROWS: i64 = 200;
pub(super) const MAX_RUNS: i64 = 200;
pub(super) const MAX_FINDINGS: i64 = 100;
pub(super) const MAX_COMPARISONS: i64 = 100;

/// Makes one row of room for a new scenario version by pruning the oldest terminal version
/// (superseded, draft or retired). Active versions are never pruned automatically.
pub(super) fn make_room_for_scenario(tx: &Transaction<'_>, project: &str) -> Result<()> {
    loop {
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM crew_counterexample_scenarios WHERE project_id=?1",
            [project],
            |row| row.get(0),
        )?;
        if count < MAX_SCENARIO_ROWS {
            return Ok(());
        }
        let candidate: Option<(String, i64)> = tx
            .query_row(
                "SELECT s.id, s.version FROM crew_counterexample_scenarios s
                 WHERE s.project_id=?1 AND s.status IN ('superseded','draft','retired')
                   AND NOT EXISTS (
                       SELECT 1 FROM crew_counterexample_findings f
                       WHERE f.project_id=?1
                         AND json_extract(f.record, '$.scenarioId') = s.id
                         AND json_extract(f.record, '$.scenarioVersion') = s.version
                         AND json_extract(f.record, '$.state') IN ('open','assigned','verifying','escalated')
                   )
                 ORDER BY s.updated_at ASC, s.version ASC LIMIT 1",
                [project],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((id, version)) = candidate else {
            return Err(CoreError::Invalid(
                "The project has reached its scenario limit and all stored scenarios are active. Delete or retire an older scenario before adding another.".into(),
            ));
        };
        tx.execute(
            "DELETE FROM crew_counterexample_scenarios WHERE project_id=?1 AND id=?2 AND version=?3",
            params![project, id, version],
        )?;
        audit(tx, project, "scenario.prune", &id)?;
    }
}

/// Makes one row of room by pruning the oldest finished run with no finding bound to it.
pub(super) fn make_room_for_run(tx: &Transaction<'_>, project: &str) -> Result<()> {
    loop {
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM crew_counterexample_runs WHERE project_id=?1",
            [project],
            |row| row.get(0),
        )?;
        if count < MAX_RUNS {
            return Ok(());
        }
        let candidate: Option<String> = tx
            .query_row(
                "SELECT r.id FROM crew_counterexample_runs r
                 WHERE r.project_id=?1
                   AND json_extract(r.record, '$.status') NOT IN ('proposed', 'running')
                   AND NOT EXISTS (
                       SELECT 1 FROM crew_counterexample_findings f
                       WHERE f.project_id=r.project_id AND f.run_id=r.id
                   )
                 ORDER BY r.created_at ASC, r.rowid ASC LIMIT 1",
                [project],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = candidate else {
            return Err(CoreError::Invalid(
                "The project has reached its run limit with no prunable finished run. Delete an older run or finding before adding another.".into(),
            ));
        };
        tx.execute(
            "DELETE FROM crew_counterexample_runs WHERE project_id=?1 AND id=?2",
            params![project, id],
        )?;
        audit(tx, project, "run.prune", &id)?;
    }
}

/// Makes one row of room by pruning the oldest terminal finding. Active findings are preserved.
pub(super) fn make_room_for_finding(tx: &Transaction<'_>, project: &str) -> Result<()> {
    loop {
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM crew_counterexample_findings WHERE project_id=?1",
            [project],
            |row| row.get(0),
        )?;
        if count < MAX_FINDINGS {
            return Ok(());
        }
        let candidate: Option<String> = tx
            .query_row(
                "SELECT id FROM crew_counterexample_findings
                 WHERE project_id=?1
                   AND json_extract(record, '$.state') IN ('verified','dismissed','stale','preExisting')
                 ORDER BY created_at ASC, rowid ASC LIMIT 1",
                [project],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = candidate else {
            return Err(CoreError::Invalid(
                "The project has reached its finding limit and every finding is still active. Dismiss or delete an older finding before adding another.".into(),
            ));
        };
        tx.execute(
            "DELETE FROM crew_counterexample_findings WHERE project_id=?1 AND id=?2",
            params![project, id],
        )?;
        audit(tx, project, "finding.prune", &id)?;
    }
}

/// Makes one row of room by pruning the oldest settled comparison not bound to a Reality run.
/// Running and open (awaitingDecision and deferred) comparisons are never pruned.
pub(super) fn make_room_for_comparison(tx: &Transaction<'_>, project: &str) -> Result<()> {
    loop {
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM crew_counterexample_comparisons WHERE project_id=?1",
            [project],
            |row| row.get(0),
        )?;
        if count < MAX_COMPARISONS {
            return Ok(());
        }
        let candidate: Option<String> = tx
            .query_row(
                "SELECT c.id FROM crew_counterexample_comparisons c
                 WHERE c.project_id=?1
                   AND json_extract(c.record, '$.state') NOT IN ('running','awaitingDecision','deferred')
                   AND NOT EXISTS (
                       SELECT 1 FROM crew_counterexample_reality_bindings b
                       WHERE b.project_id=c.project_id AND b.comparison_id=c.id
                   )
                 ORDER BY c.created_at ASC, c.rowid ASC LIMIT 1",
                [project],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = candidate else {
            return Err(CoreError::Invalid(
                "The project has reached its comparison limit with no prunable settled comparison. Delete an older settled comparison before adding another.".into(),
            ));
        };
        tx.execute(
            "DELETE FROM crew_counterexample_gate_receipts WHERE project_id=?1 AND comparison_id=?2",
            params![project, id],
        )?;
        tx.execute(
            "DELETE FROM crew_counterexample_comparisons WHERE project_id=?1 AND id=?2",
            params![project, id],
        )?;
        audit(tx, project, "comparison.prune", &id)?;
    }
}
