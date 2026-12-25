//! Batch projection for lists. Keep the large handoff, session and profile JSON off the list path.

use orbyn_contracts::{Thread, ThreadFamily};
use rusqlite::{Connection, Params, Row, params};

use super::core::{apply_run, thread_with_id};
use crate::error::{CoreError, Result};
use crate::{ACTIVE_STATES, Store, profiles, run_row};

// Pick exactly one indexed run per thread, including terminal runs. Watches are existence
// checks because a join to either watch table can multiply a thread's rows.
const SUMMARY: &str = "
    SELECT t.id AS thread_key, t.project_id, t.title, t.engine, t.model, t.effort, t.options,
           t.goal, t.scratch, t.removed_project_name, t.source, t.imported_at, t.cwd,
           t.worktree_path, t.worktree_branch, t.worktree_base, t.skill_profile,
           t.created_at, t.updated_at, t.pinned_at, t.archived_at, t.settled_at, t.snoozed_until,
           t.unread, t.auto_settle, t.position, t.parent_thread_id, t.relation,
           t.permission_mode, t.woke_at, t.visited_at, t.limit_message, t.limit_stopped_at,
           t.limit_resets_at, t.limit_resume_at,
           r.id, r.thread_id, r.state, r.error, r.started_at, r.ended_at, r.chief_comms_mode,
           r.chief_silent_handoff,
           EXISTS (SELECT 1 FROM pull_watches WHERE thread_id = t.id)
           OR EXISTS (SELECT 1 FROM issue_watches WHERE thread_id = t.id) AS watching,
           p.profile_id, p.name_at_apply, p.revision_at_apply, p.customized, p.applied_at
    FROM threads t
    LEFT JOIN runs r ON r.id = (
        SELECT id FROM runs WHERE thread_id = t.id ORDER BY started_at DESC, id DESC LIMIT 1
    )
    LEFT JOIN profile_applications p ON p.scope_kind = 'thread' AND p.scope_id = t.id";

const ORDER: &str = "ORDER BY (t.pinned_at IS NULL), t.position, t.created_at DESC";

fn summary(row: &Row<'_>) -> rusqlite::Result<Thread> {
    let mut thread = thread_with_id(row, row.get("thread_key")?)?;
    if row.get_ref("id")? != rusqlite::types::ValueRef::Null {
        apply_run(&mut thread, run_row(row)?);
    }
    if let Some(lifecycle) = thread.lifecycle.as_mut() {
        lifecycle.watching = row.get("watching")?;
    }
    if row.get_ref("profile_id")? != rusqlite::types::ValueRef::Null {
        thread.profile_application = Some(profiles::application_row(row)?);
    }
    Ok(thread)
}

fn query(conn: &Connection, sql: &str, args: impl Params) -> Result<Vec<Thread>> {
    let mut stmt = conn.prepare_cached(sql)?;
    Ok(stmt
        .query_map(args, summary)?
        .collect::<rusqlite::Result<_>>()?)
}

impl Store {
    /// Live or archived, pinned first. Keep the static predicates of the partial list indexes.
    pub fn list_threads(&self, project_id: Option<&str>, archived: bool) -> Result<Vec<Thread>> {
        let archive = if archived { "IS NOT NULL" } else { "IS NULL" };
        let project = if project_id.is_some() {
            "AND t.project_id = ?1"
        } else {
            ""
        };
        let sql = format!("{SUMMARY} WHERE t.archived_at {archive} {project} {ORDER}");
        query(&self.reader(), &sql, rusqlite::params_from_iter(project_id))
    }

    /// Project rows plus only the outside sessions that might block a shared checkout.
    pub fn explorer_threads(&self, project_id: &str, consoles: &[String]) -> Result<Vec<Thread>> {
        let sql = format!(
            "{SUMMARY}
            WHERE t.archived_at IS NULL AND t.id IN (
                SELECT id FROM threads WHERE project_id = ?1 AND archived_at IS NULL
                UNION SELECT thread_id FROM runs WHERE state IN {ACTIVE_STATES}
                UNION SELECT value FROM json_each(?2)
            ) {ORDER}"
        );
        query(
            &self.reader(),
            &sql,
            params![project_id, serde_json::to_string(consoles)?],
        )
    }

    /// Archived threads also keep the library project in use.
    pub fn project_has_threads(&self, project_id: &str) -> Result<bool> {
        Ok(self.reader().query_row(
            "SELECT EXISTS(SELECT 1 FROM threads WHERE project_id = ?1)",
            [project_id],
            |row| row.get(0),
        )?)
    }

    /// Find the root, then read all descendants (including archived ones) in depth/id order.
    /// UNION deduplicates ancestors, so a loop ends without yielding a root.
    pub fn thread_family(&self, id: &str) -> Result<ThreadFamily> {
        let conn = self.reader();
        let (root, missing): (Option<String>, bool) = conn.query_row(
            "WITH RECURSIVE ancestors(id, parent) AS (
                SELECT id, parent_thread_id FROM threads WHERE id = ?1
                UNION SELECT t.id, t.parent_thread_id FROM threads t JOIN ancestors a ON t.id = a.parent
             ) SELECT (SELECT id FROM ancestors WHERE parent IS NULL),
                 NOT EXISTS(SELECT 1 FROM ancestors) OR EXISTS(
                     SELECT 1 FROM ancestors a WHERE a.parent IS NOT NULL
                       AND NOT EXISTS(SELECT 1 FROM threads t WHERE t.id = a.parent)
                 )",
            [id], |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if missing {
            return Err(CoreError::NotFound("thread".into()));
        }
        let root =
            root.ok_or_else(|| CoreError::Invalid("A thread cannot be its own ancestor.".into()))?;
        let sql = format!(
            "WITH RECURSIVE family(id, depth) AS (
            SELECT id, 0 FROM threads WHERE id = ?1 AND parent_thread_id IS NULL
            UNION ALL SELECT t.id, family.depth + 1 FROM threads t
                JOIN family ON t.parent_thread_id = family.id
        ) {SUMMARY} JOIN family ON family.id = t.id ORDER BY family.depth, t.id"
        );
        let threads = query(&conn, &sql, [&root])?;
        if threads.is_empty() {
            return Err(CoreError::NotFound("thread".into()));
        }
        Ok(ThreadFamily {
            thread_id: id.to_owned(),
            root_thread_id: root,
            threads,
        })
    }

    /// Links to a pull in the primary repository, most recently changed first.
    pub fn threads_linked_to_pull(&self, project_id: &str, number: u64) -> Result<Vec<Thread>> {
        self.threads_linked_to_repo_pull(project_id, project_id, number)
    }

    /// Links to the exact repository and number, independent of archive status.
    pub fn threads_linked_to_repo_pull(
        &self,
        project_id: &str,
        repo_id: &str,
        number: u64,
    ) -> Result<Vec<Thread>> {
        let sql = format!(
            "{SUMMARY}
            JOIN thread_pull_requests link ON link.thread_id = t.id
            WHERE t.project_id = ?1 AND link.repo_id = ?2 AND link.number = ?3
            ORDER BY t.updated_at DESC, t.created_at DESC"
        );
        query(
            &self.reader(),
            &sql,
            params![project_id, repo_id, number as i64],
        )
    }
}
