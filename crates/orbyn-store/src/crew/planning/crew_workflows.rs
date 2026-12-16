//! Project-scoped reusable Crew workflow templates. Steps are stored as a bounded JSON array and
//! read back through the contracts; the store owns name uniqueness per project and deletion.

use orbyn_contracts::{CrewWorkflow, CrewWorkflowStep};
use rusqlite::{OptionalExtension, params};

use super::Store;
use crate::error::{CoreError, Result};

/// The cap on saved workflows in one project.
pub const MAX_CREW_WORKFLOWS: usize = 20;

fn parse_workflow(
    id: String,
    project_id: String,
    name: String,
    steps: String,
    created_at: String,
    updated_at: String,
) -> Result<CrewWorkflow> {
    let steps: Vec<CrewWorkflowStep> = serde_json::from_str(&steps).map_err(|error| {
        CoreError::Internal(format!("a saved workflow's steps do not read: {error}"))
    })?;
    Ok(CrewWorkflow {
        id,
        project_id,
        name,
        steps,
        created_at,
        updated_at,
    })
}

impl Store {
    /// How many saved workflows a project holds.
    pub fn count_crew_workflows(&self, project_id: &str) -> Result<usize> {
        Ok(self.reader().query_row(
            "SELECT COUNT(*) FROM crew_workflows WHERE project_id = ?1",
            [project_id],
            |row| row.get::<_, i64>(0),
        )? as usize)
    }

    /// Every saved workflow of a project, sorted by name (case-insensitive) then id.
    pub fn list_crew_workflows(&self, project_id: &str) -> Result<Vec<CrewWorkflow>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT id, project_id, name, steps, created_at, updated_at
             FROM crew_workflows WHERE project_id = ?1 ORDER BY name COLLATE NOCASE ASC, id ASC",
        )?;
        let rows = statement.query_map([project_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        let mut workflows = Vec::new();
        for row in rows {
            let (id, project, name, steps, created, updated) = row?;
            workflows.push(parse_workflow(id, project, name, steps, created, updated)?);
        }
        Ok(workflows)
    }

    /// One saved workflow scoped to its project; another project's or an unknown id is not found.
    pub fn crew_workflow(&self, project_id: &str, workflow_id: &str) -> Result<CrewWorkflow> {
        let raw = self
            .reader()
            .query_row(
                "SELECT id, project_id, name, steps, created_at, updated_at
                 FROM crew_workflows WHERE project_id = ?1 AND id = ?2",
                params![project_id, workflow_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, project, name, steps, created, updated)) = raw else {
            return Err(CoreError::NotFound(format!("workflow {workflow_id}")));
        };
        parse_workflow(id, project, name, steps, created, updated)
    }

    /// Inserts one workflow. The caller has already validated the template, the count cap and the
    /// name; the table's per-project unique name is the final race-safe guard.
    pub fn insert_crew_workflow(&self, workflow: &CrewWorkflow) -> Result<()> {
        let steps = serde_json::to_string(&workflow.steps)?;
        self.commit(|tx, _| {
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM crew_workflows WHERE project_id = ?1",
                [&workflow.project_id],
                |row| row.get(0),
            )?;
            if count as usize >= MAX_CREW_WORKFLOWS {
                return Err(CoreError::Invalid(format!(
                    "This project already has {MAX_CREW_WORKFLOWS} saved workflows. Delete one before saving another."
                )));
            }
            let inserted = tx.execute(
                "INSERT INTO crew_workflows (id, project_id, name, steps, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    workflow.id,
                    workflow.project_id,
                    workflow.name,
                    steps,
                    workflow.created_at,
                    workflow.updated_at,
                ],
            );
            if let Err(rusqlite::Error::SqliteFailure(error, _)) = &inserted
                && error.code == rusqlite::ErrorCode::ConstraintViolation
            {
                return Err(CoreError::Invalid(format!(
                    "A workflow named \"{}\" already exists in this project.",
                    workflow.name
                )));
            }
            inserted?;
            Ok(())
        })
    }

    /// Deletes one workflow of a project. An unknown or other-project id is not found.
    pub fn delete_crew_workflow(&self, project_id: &str, workflow_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "DELETE FROM crew_workflows WHERE project_id = ?1 AND id = ?2",
                params![project_id, workflow_id],
            )?;
            if changed == 0 {
                return Err(CoreError::NotFound(format!("workflow {workflow_id}")));
            }
            Ok(())
        })
    }
}
