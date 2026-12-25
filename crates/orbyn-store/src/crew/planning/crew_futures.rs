//! One checked transition per transaction. No worktree, engine or file I/O in these closures.
use orbyn_contracts::{FuturesExperiment as Experiment, FuturesProject, FuturesStatus as Status};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::now;

const MAX_EXPERIMENTS: i64 = 100;

fn check(tx: &Transaction<'_>, project: &str) -> Result<()> {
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

fn audit(tx: &Transaction<'_>, project: &str, action: &str, id: &str) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: "local_caller".into(),
            action: format!("crew.futures.{action}"),
            target: project.into(),
            source: "crew".into(),
            decision: None,
            thread_id: None,
            run_id: None,
            detail: json!({"experiment": id}),
        },
    )?;
    Ok(())
}

fn get(conn: &Connection, project: &str, id: &str) -> Result<Experiment> {
    let record: String = conn
        .query_row(
            "SELECT record FROM crew_futures_experiments WHERE project_id = ?1 AND id = ?2",
            params![project, id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("experiment".into()))?;
    Ok(serde_json::from_str(&record)?)
}

impl Store {
    pub fn futures_project(&self, project: &str) -> Result<FuturesProject> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_futures_experiments WHERE project_id = ?1 ORDER BY id DESC",
        )?;
        let mut experiments = vec![];
        for record in rows.query_map([project], |row| row.get::<_, String>(0))? {
            experiments.push(serde_json::from_str(&record?)?);
        }
        Ok(FuturesProject {
            // Keep the wire shape for older clients. Legacy settings no longer gate access.
            enabled: true,
            experiments,
        })
    }

    pub fn futures_get(&self, project: &str, id: &str) -> Result<Experiment> {
        get(&self.reader(), project, id)
    }

    pub fn futures_insert(&self, experiment: &Experiment) -> Result<()> {
        self.commit(|tx, _| {
            let project = &experiment.project_id;
            check(tx, project)?;
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM crew_futures_experiments WHERE project_id = ?1",
                [project],
                |row| row.get(0),
            )?;
            if count >= MAX_EXPERIMENTS {
                return Err(CoreError::Invalid(
                    "Delete an older Futures experiment before adding another.".into(),
                ));
            }
            // Hard rule 6: audit BEFORE mutating.
            audit(tx, project, "preview", &experiment.id)?;
            tx.execute(
                "INSERT INTO crew_futures_experiments(id, project_id, record) VALUES (?1, ?2, ?3)",
                params![experiment.id, project, serde_json::to_string(experiment)?],
            )?;
            Ok(())
        })
    }

    /// A competing cancel, delete or decision must win over a late result.
    pub fn futures_transition(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&mut Experiment) -> Result<()>,
    ) -> Result<Experiment> {
        self.futures_transition_in_tx(project, id, action, |_, record| change(record))
    }

    /// Same checked transition as [`Self::futures_transition`], exposing the open transaction so
    /// atomic side effects (such as promoting a Futures decision into a binding project rule)
    /// share one commit boundary.
    pub fn futures_transition_in_tx(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&Transaction<'_>, &mut Experiment) -> Result<()>,
    ) -> Result<Experiment> {
        self.commit(|tx, _| {
            check(tx, project)?;
            let mut record = get(tx, project, id)?;
            let before = record.clone();
            change(tx, &mut record)?;
            if record != before {
                record.updated_at = now();
                audit(tx, project, action, id)?;
                tx.execute(
                    "UPDATE crew_futures_experiments SET record = ?3 WHERE project_id = ?1 AND id = ?2",
                    params![project, id, serde_json::to_string(&record)?],
                )?;
            }
            Ok(record)
        })
    }

    /// Internal fail-closed cleanup only. It cannot start work, read back a user's record,
    /// overwrite a concurrent cancellation, or publish any worker-provided data.
    pub fn futures_interrupt(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_futures_experiments
                 SET record = json_set(record, '$.status', 'inconclusive', '$.updatedAt', ?3,
                     '$.report', json_object('outcome','inconclusive','reason','Replay could not finish.'))
                 WHERE project_id = ?1 AND id = ?2 AND json_extract(record, '$.status') = 'running'",
                params![project, id, now()],
            )?;
            if changed != 0 {
                audit(tx, project, "interrupt", id)?;
            }
            Ok(())
        })
    }

    pub fn futures_delete(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project)?;
            if get(tx, project, id)?.status == Status::Running {
                return Err(CoreError::Stale(
                    "Cancel the experiment before deleting it.".into(),
                ));
            }
            let derived_decisions: Vec<String> = {
                let mut stmt = tx.prepare(
                    "SELECT d.id
                     FROM crew_decisions d
                     JOIN crew_decision_versions v ON v.id = d.current_version_id
                     WHERE d.project_id = ?1
                       AND v.source_kind = 'futures_experiment'
                       AND v.source_ref_id = ?2
                     ORDER BY d.id ASC",
                )?;
                let rows = stmt.query_map(params![project, id], |row| row.get::<_, String>(0))?;
                rows.collect::<std::result::Result<Vec<_>, _>>()?
            };
            // Hard rule 6: audit the experiment and every derived decision BEFORE mutating.
            audit(tx, project, "delete", id)?;
            for decision_id in &derived_decisions {
                insert_audit(
                    tx,
                    &AuditRecord {
                        actor: "local_caller".into(),
                        action: "crew.decisions.delete".into(),
                        target: project.into(),
                        source: "crew".into(),
                        decision: None,
                        thread_id: None,
                        run_id: None,
                        detail: json!({"decisionId": decision_id}),
                    },
                )?;
            }
            for decision_id in &derived_decisions {
                tx.execute(
                    "DELETE FROM crew_decisions WHERE project_id = ?1 AND id = ?2",
                    params![project, decision_id],
                )?;
            }
            tx.execute(
                "DELETE FROM crew_futures_experiments WHERE project_id = ?1 AND id = ?2",
                params![project, id],
            )?;
            Ok(())
        })
    }
}
