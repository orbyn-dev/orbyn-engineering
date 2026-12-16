//! Counterexamples: versioned behavioral scenarios, exploration runs and findings.
//! One checked transition per transaction; no runner, browser or file I/O in these closures.
use orbyn_contracts::{
    CounterexampleFinding, CounterexampleRun, CounterexampleScenario, ScenarioStatus,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::now;

const MAX_SCENARIO_ROWS: i64 = 200;
const MAX_RUNS: i64 = 200;
const MAX_FINDINGS: i64 = 100;

pub(super) fn check(tx: &Transaction<'_>, project: &str) -> Result<()> {
    let owner = tx
        .query_row("SELECT * FROM projects WHERE id=?1", [project], project_row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(tx, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

pub(super) fn audit(tx: &Transaction<'_>, project: &str, action: &str, id: &str) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: "local_caller".into(),
            action: format!("crew.counterexamples.{action}"),
            target: project.into(),
            source: "crew".into(),
            decision: None,
            thread_id: None,
            run_id: None,
            detail: json!({"record": id}),
        },
    )?;
    Ok(())
}

pub(super) fn parse<T: serde::de::DeserializeOwned>(record: String) -> Result<T> {
    Ok(serde_json::from_str(&record)?)
}

fn scenario_record(
    conn: &Connection,
    project: &str,
    id: &str,
    version: Option<u32>,
) -> Result<Option<String>> {
    Ok(match version {
        Some(version) => conn
            .query_row(
                "SELECT record FROM crew_counterexample_scenarios WHERE project_id=?1 AND id=?2 AND version=?3",
                params![project, id, version],
                |row| row.get(0),
            )
            .optional()?,
        None => conn
            .query_row(
                "SELECT record FROM crew_counterexample_scenarios WHERE project_id=?1 AND id=?2 ORDER BY version DESC LIMIT 1",
                params![project, id],
                |row| row.get(0),
            )
            .optional()?,
    })
}

pub(super) fn latest_scenario(
    tx: &Transaction<'_>,
    project: &str,
    id: &str,
) -> Result<CounterexampleScenario> {
    let record = scenario_record(tx, project, id, None)?
        .ok_or_else(|| CoreError::NotFound("scenario".into()))?;
    parse(record)
}

fn run_record(conn: &Connection, project: &str, id: &str) -> Result<CounterexampleRun> {
    let record: String = conn
        .query_row(
            "SELECT record FROM crew_counterexample_runs WHERE project_id=?1 AND id=?2",
            params![project, id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("counterexample run".into()))?;
    parse(record)
}

fn finding_record(conn: &Connection, project: &str, id: &str) -> Result<CounterexampleFinding> {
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
    /// All scenario versions of a project, newest first. Evidence binds the exact version.
    pub fn counterexample_scenarios(&self, project: &str) -> Result<Vec<CounterexampleScenario>> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_counterexample_scenarios WHERE project_id=?1
             ORDER BY updated_at DESC, id ASC, version DESC LIMIT ?2",
        )?;
        let mut out = vec![];
        for record in rows.query_map(params![project, MAX_SCENARIO_ROWS], |row| {
            row.get::<_, String>(0)
        })? {
            out.push(parse(record?)?);
        }
        Ok(out)
    }

    pub fn counterexample_scenario(
        &self,
        project: &str,
        id: &str,
        version: Option<u32>,
    ) -> Result<CounterexampleScenario> {
        let record = scenario_record(&self.reader(), project, id, version)?
            .ok_or_else(|| CoreError::NotFound("scenario".into()))?;
        parse(record)
    }

    /// Adds a new scenario family (version 1) or one revision. A revision must name the
    /// current version and its digest; the previous row becomes superseded in the same commit.
    pub fn counterexample_add_scenario(
        &self,
        scenario: &CounterexampleScenario,
        expected_previous: Option<(u32, &str)>,
    ) -> Result<CounterexampleScenario> {
        self.commit(|tx, _| {
            let project = &scenario.project_id;
            check(tx, project)?;
            let family: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_scenarios WHERE project_id=?1 AND id=?2",
                params![project, &scenario.id],
                |row| row.get(0),
            )?;
            match expected_previous {
                None => {
                    if scenario.version != 1 || family != 0 {
                        return Err(CoreError::Invalid(
                            "That scenario already exists. Revise it instead.".into(),
                        ));
                    }
                }
                Some((version, digest)) => {
                    let previous = latest_scenario(tx, project, &scenario.id)?;
                    if previous.version != version
                        || previous.digest != digest
                        || previous.status == ScenarioStatus::Retired
                    {
                        return Err(CoreError::Stale(
                            "The scenario changed. Reopen it before revising.".into(),
                        ));
                    }
                    if scenario.version != version + 1 {
                        return Err(CoreError::Invalid(
                            "A revision advances the version by one.".into(),
                        ));
                    }
                    let mut replaced = previous;
                    replaced.status = ScenarioStatus::Superseded;
                    replaced.superseded_by = Some(scenario.version);
                    replaced.updated_at = now();
                    tx.execute(
                        "UPDATE crew_counterexample_scenarios SET record=?4, status=?5, updated_at=?6
                         WHERE project_id=?1 AND id=?2 AND version=?3",
                        params![
                            project,
                            &replaced.id,
                            replaced.version,
                            serde_json::to_string(&replaced)?,
                            crate::wire_name(replaced.status)?,
                            replaced.updated_at,
                        ],
                    )?;
                }
            }
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_scenarios WHERE project_id=?1",
                [project],
                |row| row.get(0),
            )?;
            if count >= MAX_SCENARIO_ROWS {
                return Err(CoreError::Invalid(
                    "Remove older scenario versions before adding another.".into(),
                ));
            }
            tx.execute(
                "INSERT INTO crew_counterexample_scenarios(id, project_id, version, record, digest, status, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    scenario.id,
                    project,
                    scenario.version,
                    serde_json::to_string(scenario)?,
                    scenario.digest,
                    crate::wire_name(scenario.status)?,
                    scenario.updated_at,
                ],
            )?;
            let action = if scenario.version == 1 { "scenario.add" } else { "scenario.revise" };
            audit(tx, project, action, &scenario.id)?;
            Ok(scenario.clone())
        })
    }

    /// Person-owned state change: accept a draft, retire the current version, or leave
    /// an already-active version active. The digest and current version are checked first.
    pub fn counterexample_set_scenario_status(
        &self,
        project: &str,
        id: &str,
        version: u32,
        digest: &str,
        status: ScenarioStatus,
    ) -> Result<CounterexampleScenario> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let current = latest_scenario(tx, project, id)?;
            if current.version != version {
                return Err(CoreError::Stale(
                    "A later scenario version replaced this one.".into(),
                ));
            }
            if current.digest != digest {
                return Err(CoreError::Stale(
                    "The scenario changed. Reopen it before acting.".into(),
                ));
            }
            let allowed = matches!(
                (current.status, status),
                (ScenarioStatus::Draft, ScenarioStatus::Active)
                    | (ScenarioStatus::Draft, ScenarioStatus::Retired)
                    | (ScenarioStatus::Active, ScenarioStatus::Retired)
                    | (ScenarioStatus::Active, ScenarioStatus::Active)
            );
            if !allowed {
                return Err(CoreError::Invalid(
                    "That scenario state change is not allowed.".into(),
                ));
            }
            if current.status == status {
                return Ok(current);
            }
            let mut next = current;
            next.status = status;
            next.updated_at = now();
            tx.execute(
                "UPDATE crew_counterexample_scenarios SET record=?4, status=?5, updated_at=?6
                 WHERE project_id=?1 AND id=?2 AND version=?3",
                params![
                    project,
                    id,
                    version,
                    serde_json::to_string(&next)?,
                    crate::wire_name(next.status)?,
                    next.updated_at,
                ],
            )?;
            let action = match status {
                ScenarioStatus::Active => "scenario.accept",
                ScenarioStatus::Retired => "scenario.retire",
                _ => "scenario.status",
            };
            audit(tx, project, action, id)?;
            Ok(next)
        })
    }

    pub fn counterexample_runs(&self, project: &str) -> Result<Vec<CounterexampleRun>> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_counterexample_runs WHERE project_id=?1
             ORDER BY rowid DESC LIMIT ?2",
        )?;
        let mut out = vec![];
        for record in rows.query_map(params![project, MAX_RUNS], |row| row.get::<_, String>(0))? {
            out.push(parse(record?)?);
        }
        Ok(out)
    }

    pub fn counterexample_run(&self, project: &str, id: &str) -> Result<CounterexampleRun> {
        run_record(&self.reader(), project, id)
    }

    pub fn counterexample_insert_run(&self, run: &CounterexampleRun) -> Result<()> {
        self.commit(|tx, _| {
            let project = &run.project_id;
            check(tx, project)?;
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_runs WHERE project_id=?1",
                [project],
                |row| row.get(0),
            )?;
            if count >= MAX_RUNS {
                return Err(CoreError::Invalid(
                    "Delete an older Counterexample run before adding another.".into(),
                ));
            }
            // At most one live experiment per project; a finished, stale or cancelled row does not block.
            let live: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_runs
                 WHERE project_id=?1 AND json_extract(record, '$.status') IN ('proposed', 'running')",
                [project],
                |row| row.get(0),
            )?;
            if live > 0 {
                return Err(CoreError::Invalid(
                    "Finish or cancel the running Counterexample before starting another.".into(),
                ));
            }
            // One experiment per project: a live comparison also blocks a new run.
            let live_comparisons: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_comparisons
                 WHERE project_id=?1 AND json_extract(record, '$.state') = 'running'",
                [project],
                |row| row.get(0),
            )?;
            if live_comparisons > 0 {
                return Err(CoreError::Invalid(
                    "Finish the running Counterexamples comparison before starting a run.".into(),
                ));
            }
            tx.execute(
                "INSERT INTO crew_counterexample_runs(id, project_id, scenario_id, scenario_version, record, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    run.id,
                    project,
                    run.scenario_id,
                    run.scenario_version,
                    serde_json::to_string(run)?,
                    run.created_at,
                ],
            )?;
            audit(tx, project, "run", &run.id)
        })
    }

    /// A competing cancel, stale check or late result must win over a late write.
    pub fn counterexample_transition_run(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&mut CounterexampleRun) -> Result<()>,
    ) -> Result<CounterexampleRun> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let mut record = run_record(tx, project, id)?;
            let before = record.clone();
            change(&mut record)?;
            if record != before {
                record.updated_at = now();
                audit(tx, project, action, id)?;
                tx.execute(
                    "UPDATE crew_counterexample_runs SET record=?3 WHERE project_id=?1 AND id=?2",
                    params![project, id, serde_json::to_string(&record)?],
                )?;
            }
            Ok(record)
        })
    }

    /// Internal fail-closed cleanup only. It cannot start work or publish worker data.
    pub fn counterexample_interrupt_run(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_counterexample_runs
                 SET record = json_set(record, '$.status', 'inconclusive', '$.updatedAt', ?3,
                     '$.error', 'The run could not finish.', '$.finishedAt', ?3)
                 WHERE project_id=?1 AND id=?2 AND json_extract(record, '$.status') = 'running'",
                params![project, id, now()],
            )?;
            if changed != 0 {
                audit(tx, project, "interrupt", id)?;
            }
            Ok(())
        })
    }

    pub fn counterexample_findings(&self, project: &str) -> Result<Vec<CounterexampleFinding>> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_counterexample_findings WHERE project_id=?1
             ORDER BY rowid DESC LIMIT ?2",
        )?;
        let mut out = vec![];
        for record in rows.query_map(params![project, MAX_FINDINGS], |row| {
            row.get::<_, String>(0)
        })? {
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

    pub fn counterexample_insert_finding(&self, finding: &CounterexampleFinding) -> Result<()> {
        self.commit(|tx, _| {
            let project = &finding.project_id;
            check(tx, project)?;
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM crew_counterexample_findings WHERE project_id=?1",
                [project],
                |row| row.get(0),
            )?;
            if count >= MAX_FINDINGS {
                return Err(CoreError::Invalid(
                    "Dismiss older findings before adding another.".into(),
                ));
            }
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
        self.commit(|tx, _| {
            check(tx, project)?;
            let mut record = finding_record(tx, project, id)?;
            let before = record.clone();
            change(&mut record)?;
            if record != before {
                record.updated_at = now();
                audit(tx, project, action, id)?;
                tx.execute(
                    "UPDATE crew_counterexample_findings SET record=?3 WHERE project_id=?1 AND id=?2",
                    params![project, id, serde_json::to_string(&record)?],
                )?;
            }
            Ok(record)
        })
    }
}
