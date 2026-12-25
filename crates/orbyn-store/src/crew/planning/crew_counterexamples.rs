//! Counterexamples: versioned behavioral scenarios, exploration runs and findings.
//! One checked transition per transaction; no runner, browser or file I/O in these closures.
use orbyn_contracts::{
    AgUiEvent, CounterexampleFinding, CounterexampleRun, CounterexampleScenario, RunStatus,
    ScenarioStatus,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::crew_counterexample_retention::{
    MAX_RUNS, MAX_SCENARIO_ROWS, make_room_for_run, make_room_for_scenario,
};
use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::now;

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

pub(super) fn run_record(conn: &Connection, project: &str, id: &str) -> Result<CounterexampleRun> {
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
            make_room_for_scenario(tx, project)?;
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
            make_room_for_run(tx, project)?;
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

    /// Settles a running run and, when this transition made it a repeatable failure, inserts its
    /// finding and thread events in the same transaction. A cancel or stale transition writes
    /// nothing; an existing active finding for the same digest or run is left untouched.
    pub fn counterexample_settle_run(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&mut CounterexampleRun) -> Result<()>,
        finding: Option<(&CounterexampleFinding, Vec<AgUiEvent>)>,
    ) -> Result<CounterexampleRun> {
        self.commit(|tx, appended| {
            check(tx, project)?;
            let mut record = run_record(tx, project, id)?;
            let before = record.clone();
            change(&mut record)?;
            if record == before {
                return Ok(record);
            }
            record.updated_at = now();
            audit(tx, project, action, id)?;
            tx.execute(
                "UPDATE crew_counterexample_runs SET record=?3 WHERE project_id=?1 AND id=?2",
                params![project, id, serde_json::to_string(&record)?],
            )?;
            if let Some((finding, events)) = finding
                && record.status == RunStatus::Failed
            {
                insert_settled_finding(tx, appended, project, &record, finding, &events)?;
            }
            Ok(record)
        })
    }
}

fn insert_settled_finding(
    tx: &Transaction<'_>,
    appended: &mut crate::Appended,
    project: &str,
    run: &CounterexampleRun,
    finding: &CounterexampleFinding,
    events: &[AgUiEvent],
) -> Result<()> {
    if finding.project_id != project || finding.run_id != run.id {
        return Err(CoreError::Internal(
            "the finding does not belong to the settled run".into(),
        ));
    }
    let covered: i64 = tx.query_row(
        "SELECT count(*) FROM crew_counterexample_findings
         WHERE project_id=?1 AND json_extract(record, '$.digest')=?2
           AND json_extract(record, '$.state') IN ('open','assigned','verifying','escalated')",
        params![project, finding.digest],
        |row| row.get(0),
    )?;
    let already: i64 = tx.query_row(
        "SELECT count(*) FROM crew_counterexample_findings
         WHERE project_id=?1 AND run_id=?2",
        params![project, run.id],
        |row| row.get(0),
    )?;
    if covered > 0 || already > 0 {
        return Ok(());
    }
    super::crew_counterexample_retention::make_room_for_finding(tx, project)?;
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
    audit(tx, project, "finding", &finding.id)?;
    if let Some(thread_id) = finding.thread_id.as_deref() {
        let belongs: i64 = tx.query_row(
            "SELECT count(*) FROM threads WHERE id=?1 AND project_id=?2",
            params![thread_id, project],
            |row| row.get(0),
        )?;
        if belongs > 0 {
            for event in events {
                super::insert_event(tx, appended, thread_id, None, event)?;
            }
        }
    }
    Ok(())
}
