//! One checked transition per transaction. No worktree, engine or file I/O in these closures.
use orbyn_contracts::{FuturesExperiment as Experiment, FuturesProject, FuturesStatus as Status};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::now;

const MAX_EXPERIMENTS: i64 = 100;

fn enabled(conn: &Connection, project: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM crew_futures_settings WHERE project_id = ?1 AND enabled = 1)",
        [project],
        |row| row.get(0),
    )?)
}

fn check(tx: &Transaction<'_>, project: &str, require_enabled: bool) -> Result<()> {
    let owner = tx
        .query_row("SELECT * FROM projects WHERE id=?1", [project], project_row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(tx, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    if require_enabled && !enabled(tx, project)? {
        return Err(CoreError::PolicyDenied(
            "Enable Futures for this project first.".into(),
        ));
    }
    Ok(())
}

fn audit(tx: &Transaction<'_>, project: &str, action: &str, id: Option<&str>) -> Result<()> {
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
    pub(crate) fn futures_project(&self, project: &str) -> Result<FuturesProject> {
        let conn = self.reader();
        let mut rows = conn.prepare(
            "SELECT record FROM crew_futures_experiments WHERE project_id = ?1 ORDER BY id DESC",
        )?;
        let mut experiments = vec![];
        for record in rows.query_map([project], |row| row.get::<_, String>(0))? {
            experiments.push(serde_json::from_str(&record?)?);
        }
        Ok(FuturesProject {
            enabled: enabled(&conn, project)?,
            experiments,
        })
    }

    pub(crate) fn futures_enabled(&self, project: &str) -> Result<bool> {
        enabled(&self.reader(), project)
    }

    pub(crate) fn futures_get(&self, project: &str, id: &str) -> Result<Experiment> {
        get(&self.reader(), project, id)
    }

    pub(crate) fn futures_configure(&self, project: &str, enable: bool) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project, false)?;
            tx.execute(
                "INSERT INTO crew_futures_settings(project_id, enabled) VALUES (?1, ?2)
                 ON CONFLICT(project_id) DO UPDATE SET enabled = excluded.enabled",
                params![project, enable],
            )?;
            if !enable {
                tx.execute(
                    "UPDATE crew_futures_experiments
                     SET record = json_set(record, '$.status', 'cancelled', '$.updatedAt', ?2)
                     WHERE project_id = ?1 AND json_extract(record, '$.status') IN ('proposed','running')",
                    params![project, now()],
                )?;
            }
            audit(tx, project, if enable { "enable" } else { "disable" }, None)
        })
    }

    pub(crate) fn futures_insert(&self, experiment: &Experiment) -> Result<()> {
        self.commit(|tx, _| {
            let project = &experiment.project_id;
            check(tx, project, true)?;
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
            tx.execute(
                "INSERT INTO crew_futures_experiments(id, project_id, record) VALUES (?1, ?2, ?3)",
                params![experiment.id, project, serde_json::to_string(experiment)?],
            )?;
            audit(tx, project, "preview", Some(&experiment.id))
        })
    }

    /// A competing cancel, delete, disable or decision must win over a late result.
    pub(crate) fn futures_transition(
        &self,
        project: &str,
        id: &str,
        action: &str,
        change: impl FnOnce(&mut Experiment) -> Result<()>,
    ) -> Result<Experiment> {
        self.commit(|tx, _| {
            check(tx, project, action != "cancel")?;
            let mut record = get(tx, project, id)?;
            let before = record.clone();
            change(&mut record)?;
            if record != before {
                record.updated_at = now();
                tx.execute(
                    "UPDATE crew_futures_experiments SET record = ?3 WHERE project_id = ?1 AND id = ?2",
                    params![project, id, serde_json::to_string(&record)?],
                )?;
                audit(tx, project, action, Some(id))?;
            }
            Ok(record)
        })
    }

    /// Internal fail-closed cleanup only. It cannot start work, read back a user's record,
    /// overwrite a concurrent cancellation, or publish any worker-provided data.
    pub(crate) fn futures_interrupt(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_futures_experiments
                 SET record = json_set(record, '$.status', 'inconclusive', '$.updatedAt', ?3,
                     '$.report', json_object('outcome','inconclusive','reason','Replay could not finish.'))
                 WHERE project_id = ?1 AND id = ?2 AND json_extract(record, '$.status') = 'running'",
                params![project, id, now()],
            )?;
            if changed != 0 {
                audit(tx, project, "interrupt", Some(id))?;
            }
            Ok(())
        })
    }

    pub(crate) fn futures_delete(&self, project: &str, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project, false)?;
            if get(tx, project, id)?.status == Status::Running {
                return Err(CoreError::Stale(
                    "Cancel the experiment before deleting it.".into(),
                ));
            }
            tx.execute(
                "DELETE FROM crew_futures_experiments WHERE project_id = ?1 AND id = ?2",
                params![project, id],
            )?;
            audit(tx, project, "delete", Some(id))
        })
    }
}
