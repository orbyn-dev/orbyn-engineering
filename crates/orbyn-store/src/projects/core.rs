//! Project registration, trust, metadata revisioning, and removal tombstones.

use orbyn_contracts::Project;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::util::{new_id, now};
use crate::{
    ACTIVE_STATES, Appended, AuditRecord, NewProject, Store, device_grants, insert_audit, threads,
};

impl Store {
    /// Registers a folder, untrusted, or returns the row it already has.
    pub fn add_project(&self, new: NewProject<'_>) -> Result<Project> {
        self.commit(|tx, _| {
            let existing = tx
                .query_row(
                    "SELECT * FROM projects WHERE path = ?1",
                    [new.path],
                    project_row,
                )
                .optional()?;
            if let Some(project) = existing {
                if !project.scratch || new.scratch {
                    return Ok(project);
                }
                if let Some(revived) = revive_removed(tx, &project, new.name)? {
                    return Ok(revived);
                }
                return Ok(project);
            }
            let project = Project {
                id: new_id(),
                name: new.name.to_owned(),
                path: new.path.to_owned(),
                // Orbyn made a scratch folder itself, so there is nothing to vouch for.
                trusted: new.scratch,
                is_git: new.is_git,
                created_at: now(),
                managed: new.managed,
                scratch: new.scratch,
                library: false,
                project_icon: None,
                favicon_path: None,
                metadata_revision: "0".into(),
            };
            tx.execute(
                "INSERT INTO projects (id, name, path, trusted, is_git, created_at, managed,
                    scratch)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    project.id,
                    project.name,
                    project.path,
                    project.trusted,
                    project.is_git,
                    project.created_at,
                    project.managed,
                    project.scratch
                ],
            )?;
            Ok(project)
        })
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare("SELECT * FROM projects WHERE scratch = 0 ORDER BY created_at DESC")?;
        let rows = statement.query_map([], project_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A project that is registered. A removed one is refused with `project_removed`,
    /// so nothing acts on it; `project_including_removed` reads it anyway.
    pub fn project(&self, id: &str) -> Result<Project> {
        let project = self.project_including_removed(id)?;
        let conn = self.reader();
        ensure_live(&conn, &project)?;
        Ok(project)
    }

    /// The row of a project even after its removal, which keeps its threads.
    pub fn project_including_removed(&self, id: &str) -> Result<Project> {
        find_project(&self.reader(), id)
    }

    /// Return the committed name and revision without a second, racing read.
    pub fn rename_project(&self, id: &str, name: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = find_project(tx, id)?;
            ensure_live(tx, &project)?;
            let revision = next_metadata_revision(&project.metadata_revision)?;
            tx.execute(
                "UPDATE projects SET name=?2, metadata_revision=?3 WHERE id=?1",
                params![id, name, revision],
            )?;
            find_project(tx, id)
        })
    }

    pub fn trust_project(&self, id: &str, actor: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = find_project(tx, id)?;
            ensure_live(tx, &project)?;
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "project.trust".into(),
                    target: project.path,
                    decision: None,
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: Value::Null,
                },
            )?;
            if !project.trusted {
                let revision = next_metadata_revision(&project.metadata_revision)?;
                tx.execute(
                    "UPDATE projects SET trusted=1, metadata_revision=?2 WHERE id=?1",
                    params![id, revision],
                )?;
            }
            find_project(tx, id)
        })
    }

    /// Records that the project's folder is now a Git repository. The caller ran Git;
    /// this only changes the row, keeping its metadata revision current for clients.
    pub fn mark_project_git(&self, id: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = find_project(tx, id)?;
            ensure_live(tx, &project)?;
            if project.is_git {
                return Ok(project);
            }
            let revision = next_metadata_revision(&project.metadata_revision)?;
            tx.execute(
                "UPDATE projects SET is_git=1, metadata_revision=?2 WHERE id=?1",
                params![id, revision],
            )?;
            find_project(tx, id)
        })
    }

    /// Makes a scratch folder an ordinary project for every thread in it.
    pub fn adopt_scratch(&self, project_id: &str, name: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = find_project(tx, project_id)?;
            let revision = next_metadata_revision(&project.metadata_revision)?;
            tx.execute(
                "UPDATE projects SET scratch = 0, name = ?2, metadata_revision = ?3 WHERE id = ?1",
                params![project_id, name, revision],
            )?;
            tx.execute(
                "UPDATE threads SET scratch = 0 WHERE project_id = ?1",
                [project_id],
            )?;
            find_project(tx, project_id)
        })
    }
}

fn find_project(conn: &Connection, id: &str) -> Result<Project> {
    conn.query_row("SELECT * FROM projects WHERE id = ?1", [id], project_row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))
}

fn next_metadata_revision(current: &str) -> Result<i64> {
    crate::util::primitives::project_icon::revision(current)?
        .checked_add(1)
        .ok_or_else(|| CoreError::Invalid("Project metadata revision is exhausted.".into()))
}

pub(crate) fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    let stored_icon: Option<String> = row.get("project_icon")?;
    let project_icon = stored_icon
        .as_deref()
        .map(crate::util::primitives::project_icon::read_stored)
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?
        .flatten();
    Ok(Project {
        id: row.get("id")?,
        name: row.get("name")?,
        path: row.get("path")?,
        trusted: row.get("trusted")?,
        is_git: row.get("is_git")?,
        created_at: row.get("created_at")?,
        managed: row.get("managed")?,
        scratch: row.get("scratch")?,
        library: false,
        project_icon,
        favicon_path: row.get("favicon_path")?,
        metadata_revision: row.get::<_, i64>("metadata_revision")?.to_string(),
    })
}

/// Hides a project and archives its threads under its name. The caller audits.
/// Returns the removed project's thread ids and the number of stale v2 Crew selection records
/// pruned with it.
pub(crate) fn tombstone_project(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    project: &Project,
) -> Result<(Vec<String>, usize)> {
    // Checked here, in the transaction, so a run cannot start between a caller's
    // look and this write.
    let busy: bool = tx.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM runs JOIN threads ON threads.id = runs.thread_id
             WHERE threads.project_id = ?1 AND runs.state IN {ACTIVE_STATES})"
        ),
        [&project.id],
        |row| row.get(0),
    )?;
    if busy {
        return Err(CoreError::ThreadBusy);
    }
    let stamp = now();
    let ids = project_thread_ids(tx, &project.id)?;
    for table in [
        "pull_guides",
        "project_image_history",
        "project_preferences",
        "pull_files_viewed",
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE project_id = ?1"),
            [&project.id],
        )?;
    }
    for thread in &ids {
        tx.execute("DELETE FROM pull_watches WHERE thread_id = ?1", [thread])?;
        tx.execute("DELETE FROM step_watches WHERE thread_id = ?1", [thread])?;
        tx.execute("DELETE FROM issue_watches WHERE thread_id = ?1", [thread])?;
        device_grants::delete_thread_grants(tx, thread)?;
        threads::clear_limit(tx, thread)?;
        tx.execute(
            "UPDATE threads SET removed_project_name = ?2, pinned_at = NULL,
                archived_at = COALESCE(archived_at, ?3) WHERE id = ?1",
            params![thread, project.name, stamp],
        )?;
        threads::notify(tx, appended, thread, "archive")?;
    }
    pause_project_tasks(tx, &project.id)?;
    let selections_pruned =
        crate::crew::crew_selection::prune_project_crew_selections(tx, &project.id)?;
    tx.execute(
        "UPDATE projects SET removed_at = ?2, scratch = 1, trusted = 0 WHERE id = ?1",
        params![project.id, stamp],
    )?;
    Ok((ids, selections_pruned))
}

/// Pauses every scheduled task of a project that is being removed, so none fires.
fn pause_project_tasks(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
    let mut statement = tx.prepare("SELECT id, task FROM scheduled_tasks")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(statement);
    for (id, text) in rows {
        let mut task: orbyn_contracts::ScheduledTask = serde_json::from_str(&text)?;
        if task.project_id != project_id {
            continue;
        }
        task.enabled = false;
        task.next_run_at = None;
        "paused: the project was removed".clone_into(&mut task.last_status);
        tx.execute(
            "UPDATE scheduled_tasks SET task = ?2, next_run_at = NULL WHERE id = ?1",
            params![id, serde_json::to_string(&task)?],
        )?;
    }
    Ok(())
}

/// Refuses a removed project. Works on a connection or a transaction.
pub(crate) fn ensure_live(conn: &Connection, project: &Project) -> Result<()> {
    let removed: Option<String> = conn.query_row(
        "SELECT removed_at FROM projects WHERE id = ?1",
        [&project.id],
        |row| row.get(0),
    )?;
    if removed.is_some() {
        return Err(CoreError::ProjectRemoved(project.name.clone()));
    }
    Ok(())
}

fn project_thread_ids(tx: &Transaction<'_>, project_id: &str) -> Result<Vec<String>> {
    let mut statement = tx.prepare("SELECT id FROM threads WHERE project_id = ?1")?;
    let ids = statement
        .query_map([project_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(ids)
}

/// A removed project's row, shown again because its folder was added back. It comes
/// back untrusted, and its threads stay archived with their project known again.
fn revive_removed(tx: &Transaction<'_>, row: &Project, name: &str) -> Result<Option<Project>> {
    let removed: Option<String> = tx.query_row(
        "SELECT removed_at FROM projects WHERE id = ?1",
        [&row.id],
        |r| r.get(0),
    )?;
    if removed.is_none() {
        return Ok(None);
    }
    tx.execute(
        "UPDATE projects SET removed_at = NULL, scratch = 0, trusted = 0, name = ?2
         WHERE id = ?1",
        params![row.id, name],
    )?;
    tx.execute(
        "UPDATE threads SET removed_project_name = NULL WHERE project_id = ?1",
        [&row.id],
    )?;
    Ok(Some(tx.query_row(
        "SELECT * FROM projects WHERE id = ?1",
        [&row.id],
        project_row,
    )?))
}

/// Forgets scratch projects with no thread left. The folders stay on disk.
pub(crate) fn prune_scratch(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "DELETE FROM projects WHERE scratch = 1
         AND id NOT IN (SELECT project_id FROM threads)",
        [],
    )?;
    Ok(())
}
