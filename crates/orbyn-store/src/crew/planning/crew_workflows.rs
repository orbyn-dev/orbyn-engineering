//! Project-scoped reusable Crew workflow templates. Steps are stored as a bounded JSON array and
//! read back through the contracts; the store owns name uniqueness per project and deletion.

use std::fmt::Write as _;

use orbyn_contracts::{CrewWorkflow, CrewWorkflowStep};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::Store;
use crate::error::{CoreError, Result};

/// The cap on saved workflows in one project.
pub const MAX_CREW_WORKFLOWS: usize = 20;

#[derive(serde::Serialize)]
struct CanonicalWorkflow<'a> {
    name: &'a str,
    steps: &'a [CrewWorkflowStep],
}

/// Deterministic SHA-256 hex digest of canonical `(name, steps)`.
pub fn crew_workflow_revision(name: &str, steps: &[CrewWorkflowStep]) -> String {
    let canonical = CanonicalWorkflow {
        name: name.trim(),
        steps,
    };
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn parse_workflow(
    id: String,
    project_id: String,
    name: String,
    steps: String,
    created_at: String,
    updated_at: String,
    version: i64,
    revision: String,
) -> Result<CrewWorkflow> {
    let steps: Vec<CrewWorkflowStep> = serde_json::from_str(&steps).map_err(|error| {
        CoreError::Internal(format!("a saved workflow's steps do not read: {error}"))
    })?;
    let version = u32::try_from(version).ok().filter(|&v| v >= 1).unwrap_or(1);
    let revision = if revision.trim().is_empty() {
        crew_workflow_revision(&name, &steps)
    } else {
        revision
    };
    Ok(CrewWorkflow {
        id,
        project_id,
        name,
        version,
        revision,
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
            "SELECT id, project_id, name, steps, created_at, updated_at, version, revision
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
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;
        let mut workflows = Vec::new();
        for row in rows {
            let (id, project, name, steps, created, updated, version, revision) = row?;
            workflows.push(parse_workflow(
                id, project, name, steps, created, updated, version, revision,
            )?);
        }
        Ok(workflows)
    }

    /// One saved workflow scoped to its project; another project's or an unknown id is not found.
    pub fn crew_workflow(&self, project_id: &str, workflow_id: &str) -> Result<CrewWorkflow> {
        let raw = self
            .reader()
            .query_row(
                "SELECT id, project_id, name, steps, created_at, updated_at, version, revision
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
                        row.get::<_, i64>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, project, name, steps, created, updated, version, revision)) = raw else {
            return Err(CoreError::NotFound(format!("workflow {workflow_id}")));
        };
        parse_workflow(
            id, project, name, steps, created, updated, version, revision,
        )
    }

    /// Inserts one workflow. The caller has already validated the template, the count cap and the
    /// name; the table's per-project unique name is the final race-safe guard.
    pub fn insert_crew_workflow(&self, workflow: &CrewWorkflow) -> Result<()> {
        let steps = serde_json::to_string(&workflow.steps)?;
        let version = i64::from(workflow.version.max(1));
        let revision = if workflow.revision.trim().is_empty() {
            crew_workflow_revision(&workflow.name, &workflow.steps)
        } else {
            workflow.revision.clone()
        };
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
                "INSERT INTO crew_workflows (id, project_id, name, steps, created_at, updated_at, version, revision)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    workflow.id,
                    workflow.project_id,
                    workflow.name,
                    steps,
                    workflow.created_at,
                    workflow.updated_at,
                    version,
                    revision,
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

#[cfg(test)]
mod tests {
    use orbyn_contracts::{CrewWorkflowRole, CrewWorkflowStep, CrewWorkflowStepKind};

    use super::*;
    use crate::NewProject;

    fn sample_steps() -> Vec<CrewWorkflowStep> {
        vec![CrewWorkflowStep {
            id: "work".into(),
            label: "Do work".into(),
            kind: CrewWorkflowStepKind::Work,
            role: CrewWorkflowRole::Builder,
            depends_on: Vec::new(),
            review: false,
            review_kind: None,
            check: None,
            prompt_template: Some("Do {objective}".into()),
        }]
    }

    #[test]
    fn migration_159_supports_legacy_empty_revision_and_rewind_replay() {
        let dir = orbyn_util::testing::TempDir::new();
        let db_path = dir.path().join("workflows-159.sqlite3");
        let store = Store::open(&db_path, "epoch-1").unwrap();
        let repo_path = dir.path().join("repo");
        let repo_str = repo_path.to_string_lossy();
        let project = store
            .add_project(NewProject {
                name: "proj",
                path: &repo_str,
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let steps = sample_steps();
        let steps_json = serde_json::to_string(&steps).unwrap();

        // Insert a legacy row with default version=1 and empty revision.
        store
            .writer_for_test()
            .execute(
                "INSERT INTO crew_workflows (id, project_id, name, steps, created_at, updated_at)
                 VALUES ('wf-old', ?1, 'Old Template', ?2, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                params![&project.id, &steps_json],
            )
            .unwrap();

        let loaded = store.crew_workflow(&project.id, "wf-old").unwrap();
        assert_eq!(loaded.version, 1);
        assert_eq!(
            loaded.revision,
            crew_workflow_revision("Old Template", &steps)
        );

        // Simulate migration 159 rewind and reopen: must succeed idempotently without losing rows.
        store
            .writer_for_test()
            .execute("DELETE FROM schema_migrations WHERE version = 159", [])
            .unwrap();
        drop(store);

        let reopened = Store::open(&db_path, "epoch-2").unwrap();
        let still_there = reopened.crew_workflow(&project.id, "wf-old").unwrap();
        assert_eq!(still_there.version, 1);
        assert_eq!(
            still_there.revision,
            crew_workflow_revision("Old Template", &steps)
        );
    }
}
