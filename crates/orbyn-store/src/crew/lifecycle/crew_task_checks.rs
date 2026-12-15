//! Persistent check definitions saved by a person from a closed Crew task's report (migration 111).
//!
//! Stored in `crew_task_checks` completely apart from `crew_answer_keys`, `crew_evidence`, and `crew_gates`:
//! adding a check here never modifies the task's answer key, never writes verification evidence or gates,
//! and never re-runs the closed task automatically.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::json;

use super::crew::find_task;
use super::crew_rerun::audit;
use super::{Store, new_id, now};
use crate::error::{CoreError, Result};
use crate::util::primitives::crew_lifecycle::is_final;

/// Maximum persistent check definitions saved per task.
pub const MAX_SAVED_CHECKS_PER_TASK: usize = 50;

/// One persistent check definition saved from a closed task's report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrewTaskCheck {
    pub id: String,
    pub task_id: String,
    pub project_id: String,
    pub kind: String,
    pub proves: String,
    pub does_not_prove: Option<String>,
    pub params: String,
    pub created_at: String,
    pub created_by: String,
}

/// Validated fields to persist as a new `crew_task_checks` row inside one atomic transaction.
pub struct NewCrewTaskCheck<'a> {
    pub task_id: &'a str,
    pub kind: &'a str,
    pub proves: &'a str,
    pub does_not_prove: Option<&'a str>,
    pub params_json: &'a str,
    pub actor: &'a str,
}

fn task_check_row(row: &Row<'_>) -> rusqlite::Result<CrewTaskCheck> {
    Ok(CrewTaskCheck {
        id: row.get("id")?,
        task_id: row.get("task_id")?,
        project_id: row.get("project_id")?,
        kind: row.get("kind")?,
        proves: row.get("proves")?,
        does_not_prove: row.get("does_not_prove")?,
        params: row.get("params")?,
        created_at: row.get("created_at")?,
        created_by: row.get("created_by")?,
    })
}

fn trusted_task_project(conn: &Connection, task_id: &str) -> Result<(String, String)> {
    let owner: String = conn
        .query_row(
            "SELECT COALESCE((SELECT lead_thread_id FROM crew_runs WHERE task_id = ?1), crew_id)
             FROM crew_tasks WHERE id = ?1",
            [task_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("crew task {task_id}")))?;
    let row: Option<(String, String, bool)> = conn
        .query_row(
            "SELECT p.id, p.path, p.trusted FROM threads t
             JOIN projects p ON p.id = t.project_id
             WHERE t.id = ?1 AND p.removed_at IS NULL
             UNION ALL
             SELECT p.id, p.path, p.trusted FROM crew_background_runs r
             JOIN crew_background b ON b.id = r.background_id
             JOIN projects p ON p.id = b.project_id
             WHERE r.id = ?1 AND p.removed_at IS NULL
             LIMIT 1",
            [&owner],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match row {
        Some((project_id, path, true)) => Ok((project_id, path)),
        _ => Err(CoreError::FolderUntrusted),
    }
}

impl Store {
    /// Resolves `(project_id, project_path)` for a trusted work task, failing closed with
    /// [`CoreError::NotFound`] or [`CoreError::FolderUntrusted`].
    pub fn trusted_crew_task_project(&self, task_id: &str) -> Result<(String, String)> {
        if !self.crew_task_is_work(task_id)? {
            return Err(CoreError::NotFound(format!("crew task {task_id}")));
        }
        trusted_task_project(&self.reader(), task_id)
    }

    /// Reads all persistent check definitions saved for `task_id`, oldest first.
    pub fn crew_task_checks(&self, task_id: &str) -> Result<Vec<CrewTaskCheck>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT id, task_id, project_id, kind, proves, does_not_prove, params, created_at, created_by
             FROM crew_task_checks
             WHERE task_id = ?1
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map([task_id], task_check_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Atomically verifies the closed work task, trusted project, and per-task cap, writes
    /// `crew.task.add_check` to `audit_events`, and inserts the row into `crew_task_checks`.
    pub fn add_crew_task_check(&self, input: NewCrewTaskCheck<'_>) -> Result<CrewTaskCheck> {
        self.commit(|tx, _| {
            let task = find_task(tx, input.task_id)?;
            let is_work: bool = tx.query_row(
                "SELECT COUNT(*) FROM crew_tasks
                 WHERE id = ?1
                   AND id NOT IN (SELECT task_id FROM crew_reviews)
                   AND id NOT IN (SELECT fix_task_id FROM crew_fixes)",
                [&task.id],
                |row| row.get::<_, u32>(0),
            )? == 1;
            if !is_work {
                return Err(CoreError::NotFound(format!("crew task {}", input.task_id)));
            }
            let (project_id, _) = trusted_task_project(tx, &task.id)?;
            if !is_final(&task.state) {
                return Err(CoreError::CrewTaskBusy(
                    "Only a closed task can save a persistent check.".into(),
                ));
            }
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM crew_task_checks WHERE task_id = ?1",
                [&task.id],
                |row| row.get(0),
            )?;
            if count >= i64::try_from(MAX_SAVED_CHECKS_PER_TASK).unwrap_or(50) {
                return Err(CoreError::CrewTaskBusy(format!(
                    "This task already has the maximum of {MAX_SAVED_CHECKS_PER_TASK} saved checks."
                )));
            }
            let id = format!("chk-{}", new_id());
            let created_at = now();
            audit(
                tx,
                input.actor,
                "crew.task.add_check",
                &task.id,
                json!({
                    "check_id": id,
                    "kind": input.kind,
                }),
            )?;
            tx.execute(
                "INSERT INTO crew_task_checks
                 (id, task_id, project_id, kind, proves, does_not_prove, params, created_at, created_by)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    task.id,
                    project_id,
                    input.kind,
                    input.proves,
                    input.does_not_prove,
                    input.params_json,
                    created_at,
                    input.actor,
                ],
            )?;
            Ok(CrewTaskCheck {
                id,
                task_id: task.id,
                project_id,
                kind: input.kind.to_owned(),
                proves: input.proves.to_owned(),
                does_not_prove: input.does_not_prove.map(str::to_owned),
                params: input.params_json.to_owned(),
                created_at,
                created_by: input.actor.to_owned(),
            })
        })
    }
}
