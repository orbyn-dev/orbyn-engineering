//! Counterexample findings: bounded storage, the one-finding-per-run lookup and the checked
//! lifecycle transition that atomically stops a superseded waiting repair task.
use orbyn_contracts::{CounterexampleFinding, FindingState};
use rusqlite::{Connection, OptionalExtension, params};

use super::Store;
use super::crew_counterexample_retention::make_room_for_finding;
use super::crew_counterexamples::{audit, check, parse};
use crate::error::{CoreError, Result};
use crate::util::now;

pub(super) fn finding_record(
    conn: &Connection,
    project: &str,
    id: &str,
) -> Result<CounterexampleFinding> {
    let record: String = conn
        .query_row(
            "SELECT record FROM crew_counterexample_findings WHERE project_id=?1 AND id=?2",
            params![project, id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("counterexample finding".into()))?;
    parse(record)
}

impl Store {
    pub fn counterexample_findings(&self, project: &str) -> Result<Vec<CounterexampleFinding>> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_counterexample_findings WHERE project_id=?1
             ORDER BY rowid DESC LIMIT ?2",
        )?;
        let mut out = vec![];
        for record in rows.query_map(
            params![project, super::crew_counterexample_retention::MAX_FINDINGS],
            |row| row.get::<_, String>(0),
        )? {
            out.push(parse(record?)?);
        }
        Ok(out)
    }

    pub fn counterexample_finding(&self, project: &str, id: &str) -> Result<CounterexampleFinding> {
        finding_record(&self.reader(), project, id)
    }

    /// One finding per failed run makes finding creation idempotent across retries.
    pub fn counterexample_finding_for_run(
        &self,
        project: &str,
        run_id: &str,
    ) -> Result<Option<CounterexampleFinding>> {
        let conn = self.reader();
        let record: Option<String> = conn
            .query_row(
                "SELECT record FROM crew_counterexample_findings
                 WHERE project_id=?1 AND run_id=?2 ORDER BY rowid ASC LIMIT 1",
                params![project, run_id],
                |row| row.get(0),
            )
            .optional()?;
        match record {
            Some(record) => Ok(Some(parse(record)?)),
            None => Ok(None),
        }
    }

    /// Finds the latest finding for one scenario version (the finding digest names the version and
    /// its digest, not a run), so rerunning a scenario does not duplicate an active finding or reset
    /// its repair attempts; after a finding was verified or dismissed, a new failure starts a new
    /// record and this returns the newest one.
    pub fn counterexample_finding_by_digest(
        &self,
        project: &str,
        digest: &str,
    ) -> Result<Option<CounterexampleFinding>> {
        let conn = self.reader();
        let record: Option<String> = conn
            .query_row(
                "SELECT record FROM crew_counterexample_findings
                 WHERE project_id=?1 AND json_extract(record, '$.digest')=?2
                 ORDER BY rowid DESC LIMIT 1",
                params![project, digest],
                |row| row.get(0),
            )
            .optional()?;
        match record {
            Some(record) => Ok(Some(parse(record)?)),
            None => Ok(None),
        }
    }

    /// The active finding whose repair or independent-verifier task matches `task_id`.
    pub fn counterexample_finding_by_task(
        &self,
        task_id: &str,
    ) -> Result<Option<CounterexampleFinding>> {
        let conn = self.reader();
        let record: Option<String> = conn
            .query_row(
                "SELECT record FROM crew_counterexample_findings
                 WHERE json_extract(record, '$.assignment.taskId')=?1
                    OR json_extract(record, '$.assignment.verifierTaskId')=?1
                 ORDER BY rowid DESC LIMIT 1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?;
        match record {
            Some(record) => Ok(Some(parse(record)?)),
            None => Ok(None),
        }
    }

    /// Escalated findings across projects, newest first, for the needs-you inbox.
    pub fn counterexample_escalated_findings(&self) -> Result<Vec<CounterexampleFinding>> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_counterexample_findings
             WHERE json_extract(record, '$.state')='escalated'
             ORDER BY rowid DESC LIMIT ?1",
        )?;
        let mut out = vec![];
        for record in rows.query_map(
            params![super::crew_counterexample_retention::MAX_FINDINGS],
            |row| row.get::<_, String>(0),
        )? {
            out.push(parse(record?)?);
        }
        Ok(out)
    }

    pub fn counterexample_insert_finding(&self, finding: &CounterexampleFinding) -> Result<()> {
        self.commit(|tx, _| {
            let project = &finding.project_id;
            check(tx, project)?;
            make_room_for_finding(tx, project)?;
            tx.execute(
                "INSERT INTO crew_counterexample_findings(id, project_id, run_id, record, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    finding.id,
                    project,
                    finding.run_id,
                    serde_json::to_string(finding)?,
                    finding.created_at,
                ],
            )?;
            audit(tx, project, "finding", &finding.id)
        })
    }

    pub fn counterexample_transition_finding(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&mut CounterexampleFinding) -> Result<()>,
    ) -> Result<CounterexampleFinding> {
        self.counterexample_transition_for_repair(project, id, action, None, change)
    }

    /// Keep job cancellation and policy changes ordered with the finding transition.
    /// The key binds the finding, revision, attempt and exact policy that authorized the task.
    pub fn counterexample_transition_for_repair(
        &self,
        project: &str,
        id: &str,
        action: &str,
        guard: Option<(String, String)>,
        change: impl FnOnce(&mut CounterexampleFinding) -> Result<()>,
    ) -> Result<CounterexampleFinding> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let mut record = finding_record(tx, project, id)?;
            if let Some((key, version)) = guard {
                let authorized: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM crew_maintenance_jobs j
                       JOIN crew_maintenance_policies p ON j.project_id=p.project_id
                      WHERE j.project_id=?1 AND j.job_key=?2 AND p.policy_version=?3
                        AND j.feature_key=?4 AND j.source_revision=?5 AND j.status='running'
                        AND j.trigger_origin='reproducible_regression'
                        AND json_extract(p.policy_json, '$.mode') IN ('autonomous', 'continuous')
                        AND json_extract(p.policy_json, '$.paused')=0
                        AND json_extract(p.policy_json, '$.revoked')=0)",
                    params![project, key, version, record.scenario_id, record.source_revision],
                    |row| row.get(0),
                )?;
                if !authorized {
                    return Err(CoreError::Stale("Repair job cancelled or authorization changed.".into()));
                }
            }
            let before = record.clone();
            change(&mut record)?;
            if record != before {
                record.updated_at = now();
                audit(tx, project, action, id)?;
                tx.execute(
                    "UPDATE crew_counterexample_findings SET record=?3 WHERE project_id=?1 AND id=?2",
                    params![project, id, serde_json::to_string(&record)?],
                )?;
                let previous_task = before
                    .assignment
                    .as_ref()
                    .and_then(|assignment| assignment.task_id.clone());
                let next_task = record
                    .assignment
                    .as_ref()
                    .and_then(|assignment| assignment.task_id.clone());
                let replaced = previous_task.is_some() && previous_task != next_task;
                let dismissed = record.state == FindingState::Dismissed
                    && before.state != FindingState::Dismissed;
                if let Some(task_id) = previous_task
                    && (replaced || dismissed)
                {
                    super::crew_runs::stop_needs_person_task(tx, &task_id)?;
                }
            }
            Ok(record)
        })
    }
}
