//! Counterexamples retention: bounded tables that cannot wedge a project, plus explicit
//! person-owned DELETE cleanup. Expired terminal rows are pruned inside the same transaction that
//! makes room for a new row; active findings, live runs, running comparisons and Reality-bound
//! comparisons are never pruned.
use orbyn_contracts::{
    CounterexampleRetentionReport, CounterexampleRetentionRequest, FindingState, RunStatus,
};
use rusqlite::{OptionalExtension, Transaction, params};

use super::Store;
use super::crew_counterexample_comparisons::comparison_record;
use super::crew_counterexample_findings::finding_record;
use super::crew_counterexamples::{audit, check, run_record};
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

fn retention_count(tx: &Transaction<'_>, table: &str, project: &str) -> Result<i64> {
    Ok(tx.query_row(
        &format!("SELECT count(*) FROM {table} WHERE project_id=?1"),
        [project],
        |row| row.get(0),
    )?)
}

fn trim_scenarios(tx: &Transaction<'_>, project: &str, count: i64, keep: u32) -> Result<u32> {
    let keep_rows = i64::from(keep);
    if count <= keep_rows {
        return Ok(0);
    }
    let want = count - keep_rows;
    let mut stmt = tx.prepare(
        "SELECT s.id, s.version FROM crew_counterexample_scenarios s
         WHERE s.project_id=?1 AND s.status IN ('superseded','draft','retired')
           AND NOT EXISTS (SELECT 1 FROM crew_counterexample_findings f
             WHERE f.project_id=?1 AND json_extract(f.record, '$.scenarioId')=s.id
               AND json_extract(f.record, '$.scenarioVersion')=s.version
               AND json_extract(f.record, '$.state') IN ('open','assigned','verifying','escalated'))
         ORDER BY s.updated_at ASC, s.version ASC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![project, want], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let chosen = rows.collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
    if (chosen.len() as i64) < want {
        return Err(CoreError::Invalid(format!(
            "Cannot keep at most {keep} scenario versions: {} are still active or referenced.",
            count - chosen.len() as i64
        )));
    }
    for (id, version) in &chosen {
        tx.execute(
            "DELETE FROM crew_counterexample_scenarios WHERE project_id=?1 AND id=?2 AND version=?3",
            params![project, id, version],
        )?;
        audit(tx, project, "scenario.retention", id)?;
    }
    Ok(chosen.len() as u32)
}

fn trim(tx: &Transaction<'_>, project: &str, kind: &str, count: i64, keep: u32) -> Result<u32> {
    let keep_rows = i64::from(keep);
    if count <= keep_rows {
        return Ok(0);
    }
    let candidates = match kind {
        "finding" => FINDING_CANDIDATES,
        "run" => RUN_CANDIDATES,
        _ => COMPARISON_CANDIDATES,
    };
    let want = count - keep_rows;
    let mut stmt = tx.prepare(candidates)?;
    let rows = stmt.query_map(params![project, want], |row| row.get(0))?;
    let chosen = rows.collect::<rusqlite::Result<Vec<String>>>()?;
    if (chosen.len() as i64) < want {
        return Err(CoreError::Invalid(format!(
            "Cannot keep at most {keep} {kind}s: {} are still active or referenced.",
            count - chosen.len() as i64
        )));
    }
    let table = format!("crew_counterexample_{kind}s");
    let action = format!("{kind}.retention");
    for id in &chosen {
        if kind == "comparison" {
            tx.execute(
                "DELETE FROM crew_counterexample_gate_receipts WHERE project_id=?1 AND comparison_id=?2",
                params![project, id],
            )?;
        }
        tx.execute(
            &format!("DELETE FROM {table} WHERE project_id=?1 AND id=?2"),
            params![project, id],
        )?;
        audit(tx, project, &action, id)?;
    }
    Ok(chosen.len() as u32)
}

const RUN_CANDIDATES: &str = "SELECT r.id FROM crew_counterexample_runs r
    WHERE r.project_id=?1
      AND json_extract(r.record, '$.status') NOT IN ('proposed', 'running')
      AND NOT EXISTS (SELECT 1 FROM crew_counterexample_findings f
        WHERE f.project_id=r.project_id AND f.run_id=r.id)
    ORDER BY r.created_at ASC, r.rowid ASC LIMIT ?2";

const FINDING_CANDIDATES: &str = "SELECT id FROM crew_counterexample_findings
    WHERE project_id=?1
      AND json_extract(record, '$.state') IN ('verified','dismissed','stale','preExisting')
    ORDER BY created_at ASC, rowid ASC LIMIT ?2";

const COMPARISON_CANDIDATES: &str = "SELECT c.id FROM crew_counterexample_comparisons c
    WHERE c.project_id=?1
      AND json_extract(c.record, '$.state') NOT IN ('running','awaitingDecision','deferred')
      AND NOT EXISTS (SELECT 1 FROM crew_counterexample_reality_bindings b
        WHERE b.project_id=c.project_id AND b.comparison_id=c.id)
    ORDER BY c.created_at ASC, c.rowid ASC LIMIT ?2";
fn active_finding_for_scenario(
    tx: &Transaction<'_>,
    project: &str,
    scenario: &str,
) -> Result<bool> {
    let count: i64 = tx.query_row(
        "SELECT count(*) FROM crew_counterexample_findings
         WHERE project_id=?1 AND json_extract(record, '$.scenarioId')=?2
           AND json_extract(record, '$.state') IN ('open','assigned','verifying','escalated')",
        params![project, scenario],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

impl Store {
    /// A person trims the bounded Counterexamples tables to explicit per-list caps, removing the
    /// oldest eligible terminal rows. A dry run reports the same counts and changes nothing.
    pub fn counterexample_retention(
        &self,
        project: &str,
        request: &CounterexampleRetentionRequest,
    ) -> Result<CounterexampleRetentionReport> {
        self.commit(|tx, _| {
            check(tx, project)?;
            if request.dry_run {
                tx.execute_batch("SAVEPOINT counterexample_retention_dry_run;")?;
            }
            let mut report = CounterexampleRetentionReport {
                dry_run: request.dry_run,
                ..Default::default()
            };
            if let Some(keep) = request.scenarios {
                let count = retention_count(tx, "crew_counterexample_scenarios", project)?;
                report.removed_scenarios = trim_scenarios(tx, project, count, keep)?;
            }
            // Findings release referenced runs; trim findings before runs so a clear-all succeeds.
            if let Some(keep) = request.findings {
                let count = retention_count(tx, "crew_counterexample_findings", project)?;
                report.removed_findings = trim(tx, project, "finding", count, keep)?;
            }
            if let Some(keep) = request.runs {
                let count = retention_count(tx, "crew_counterexample_runs", project)?;
                report.removed_runs = trim(tx, project, "run", count, keep)?;
            }
            if let Some(keep) = request.comparisons {
                let count = retention_count(tx, "crew_counterexample_comparisons", project)?;
                report.removed_comparisons = trim(tx, project, "comparison", count, keep)?;
            }
            if request.dry_run {
                tx.execute_batch(
                    "ROLLBACK TO counterexample_retention_dry_run;
                     RELEASE counterexample_retention_dry_run;",
                )?;
            }
            Ok(report)
        })
    }

    /// A person removes a scenario family and all its versions. An active finding bound to the
    /// scenario must be dismissed or verified first; recorded runs stay as evidence.
    pub fn counterexample_delete_scenario(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project)?;
            super::crew_counterexamples::latest_scenario(tx, project, id)?;
            if active_finding_for_scenario(tx, project, id)? {
                return Err(CoreError::Invalid(
                    "Dismiss or verify the active finding before deleting its scenario.".into(),
                ));
            }
            tx.execute(
                "DELETE FROM crew_counterexample_scenarios WHERE project_id=?1 AND id=?2",
                params![project, id],
            )?;
            audit(tx, project, "scenario.delete", id)?;
            Ok(())
        })
    }

    /// A person removes one finished run. A live run must be cancelled, and a finding-bearing
    /// run keeps its record until that finding is removed.
    pub fn counterexample_delete_run(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let run = run_record(tx, project, id)?;
            if matches!(run.status, RunStatus::Proposed | RunStatus::Running) {
                return Err(CoreError::Invalid(
                    "Cancel the running Counterexample before deleting it.".into(),
                ));
            }
            let referenced: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_findings WHERE project_id=?1 AND run_id=?2",
                params![project, id],
                |row| row.get(0),
            )?;
            if referenced > 0 {
                return Err(CoreError::Invalid(
                    "Delete the finding that references this run before deleting the run.".into(),
                ));
            }
            tx.execute(
                "DELETE FROM crew_counterexample_runs WHERE project_id=?1 AND id=?2",
                params![project, id],
            )?;
            audit(tx, project, "run.delete", id)?;
            Ok(())
        })
    }

    /// A person removes one terminal finding. An active finding is dismissed or verified first.
    pub fn counterexample_delete_finding(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let finding = finding_record(tx, project, id)?;
            if !matches!(
                finding.state,
                FindingState::Dismissed
                    | FindingState::Verified
                    | FindingState::Stale
                    | FindingState::PreExisting
            ) {
                return Err(CoreError::Invalid(
                    "Dismiss or verify the finding before deleting it.".into(),
                ));
            }
            tx.execute(
                "DELETE FROM crew_counterexample_findings WHERE project_id=?1 AND id=?2",
                params![project, id],
            )?;
            audit(tx, project, "finding.delete", id)?;
            Ok(())
        })
    }

    /// A person removes one settled comparison and its gate receipts. A running comparison must
    /// be cancelled first; a comparison bound to Reality is protected evidence.
    pub fn counterexample_delete_comparison(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let record = comparison_record(tx, project, id)?;
            match record.state {
                orbyn_contracts::ComparisonState::Running => {
                    return Err(CoreError::Invalid(
                        "Cancel the running comparison before deleting it.".into(),
                    ));
                }
                orbyn_contracts::ComparisonState::AwaitingDecision
                | orbyn_contracts::ComparisonState::Deferred => {
                    return Err(CoreError::Invalid(
                        "Answer or dismiss the open comparison question before deleting it."
                            .into(),
                    ));
                }
                _ => {}
            }
            let bound: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_reality_bindings
                 WHERE project_id=?1 AND comparison_id=?2",
                params![project, id],
                |row| row.get(0),
            )?;
            if bound > 0 {
                return Err(CoreError::Invalid(
                    "A comparison bound to Reality is kept as evidence and cannot be deleted."
                        .into(),
                ));
            }
            tx.execute(
                "DELETE FROM crew_counterexample_gate_receipts WHERE project_id=?1 AND comparison_id=?2",
                params![project, id],
            )?;
            tx.execute(
                "DELETE FROM crew_counterexample_comparisons WHERE project_id=?1 AND id=?2",
                params![project, id],
            )?;
            audit(tx, project, "comparison.delete", id)?;
            Ok(())
        })
    }
}
