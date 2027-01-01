//! Batched single-query thread hydration helpers (latest run, watch flag, applied profile).

use orbyn_contracts::{ProfileApplication, Run, RunState, Thread};
use rusqlite::Row;

use super::thread_row;
use crate::{Store, error::Result, parse_wire};

pub(crate) fn hydrated_select(from_clause: &str) -> String {
    format!(
        "SELECT t.id, t.project_id, t.title, t.engine, t.model, t.effort, t.options, t.goal, \
         t.scratch, t.removed_project_name, t.source, t.imported_at, t.cwd, t.worktree_path, \
         t.worktree_branch, t.worktree_base, t.skill_profile, t.created_at, t.updated_at, \
         t.pinned_at, t.archived_at, t.settled_at, t.snoozed_until, t.unread, t.auto_settle, \
         t.position, t.parent_thread_id, t.relation, t.permission_mode, t.woke_at, \
         t.limit_message, t.limit_stopped_at, t.limit_resets_at, t.limit_resume_at, t.visited_at, \
         r.id AS run_id, r.state AS run_state, r.error AS run_error, \
         r.started_at AS run_started_at, r.ended_at AS run_ended_at, \
         r.chief_comms_mode AS run_chief_comms_mode, r.chief_silent_handoff AS run_chief_silent_handoff, \
         (EXISTS (SELECT 1 FROM pull_watches pw WHERE pw.thread_id = t.id) \
          OR EXISTS (SELECT 1 FROM issue_watches iw WHERE iw.thread_id = t.id)) AS watching, \
         pa.profile_id AS pa_profile_id, pa.name_at_apply AS pa_name_at_apply, \
         pa.revision_at_apply AS pa_revision_at_apply, pa.customized AS pa_customized, \
         pa.applied_at AS pa_applied_at \
         {from_clause} \
         LEFT JOIN runs r ON r.id = (SELECT r2.id FROM runs r2 WHERE r2.thread_id = t.id ORDER BY r2.started_at DESC, r2.id DESC LIMIT 1) \
         LEFT JOIN profile_applications pa ON pa.scope_kind = 'thread' AND pa.scope_id = t.id"
    )
}

pub(super) fn hydrated_thread_row(row: &Row<'_>) -> rusqlite::Result<Thread> {
    let mut thread = thread_row(row)?;
    if let Some(run_id) = row.get::<_, Option<String>>("run_id")? {
        let state: RunState = parse_wire(0, row.get::<_, String>("run_state")?)?;
        let chief_comms_mode = row
            .get::<_, Option<String>>("run_chief_comms_mode")?
            .map(|raw| parse_wire(0, raw))
            .transpose()?;
        let silent = row
            .get::<_, Option<i64>>("run_chief_silent_handoff")?
            .unwrap_or(0)
            != 0;
        thread.last_run_state = Some(state);
        thread.last_run_silent_handoff = silent.then_some(true);
        if !state.is_terminal() {
            thread.active_run = Some(Run {
                id: run_id,
                thread_id: thread.id.clone(),
                state,
                error: row.get("run_error")?,
                started_at: row.get::<_, String>("run_started_at")?,
                ended_at: row.get("run_ended_at")?,
                chief_comms_mode,
                chief_silent_handoff: silent,
            });
        }
    }
    if let Some(lifecycle) = thread.lifecycle.as_mut() {
        lifecycle.watching = row.get::<_, i64>("watching")? != 0;
    }
    if let Some(profile_id) = row.get::<_, Option<String>>("pa_profile_id")? {
        thread.profile_application = Some(ProfileApplication {
            profile_id,
            name: row.get("pa_name_at_apply")?,
            revision: u32::try_from(row.get::<_, i64>("pa_revision_at_apply")?).unwrap_or(u32::MAX),
            customized: row.get("pa_customized")?,
            applied_at: row.get("pa_applied_at")?,
        });
    }
    Ok(thread)
}

impl crate::Store {
    /// One query for this project and outside sessions that can block shared checkouts.
    pub fn explorer_threads(
        &self,
        project_id: &str,
        consoles: &[String],
    ) -> crate::Result<Vec<Thread>> {
        let sql = format!(
            "{} WHERE t.archived_at IS NULL AND t.id IN (
                SELECT id FROM threads WHERE project_id = ?1 AND archived_at IS NULL
                UNION SELECT thread_id FROM runs WHERE state IN {}
                UNION SELECT value FROM json_each(?2)
            ) ORDER BY (t.pinned_at IS NULL), t.position, t.created_at DESC",
            hydrated_select("FROM threads t"),
            crate::ACTIVE_STATES
        );
        let conn = self.reader();
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(
            rusqlite::params![project_id, serde_json::to_string(consoles)?],
            hydrated_thread_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub struct ProgressThread {
    pub id: String,
    pub project_id: String,
    pub updated_at: String,
    pub last_run_state: Option<orbyn_contracts::RunState>,
}

impl Store {
    /// Only for the selected page. Keep imported and delegated titles out of
    /// consideration, and return just the first user message for comparison.
    pub fn progress_title(&self, id: &str) -> Result<(String, String)> {
        let conn = self.reader();
        let mut query = conn.prepare_cached(
            "SELECT t.title, m.text FROM threads t
             JOIN thread_messages m ON m.thread_id=t.id
             WHERE t.id=?1 AND t.source IS NULL AND t.imported_at IS NULL
             AND t.parent_thread_id IS NULL AND t.relation IS NULL
             AND t.archived_at IS NULL AND m.role='user'
             ORDER BY m.seq LIMIT 1",
        )?;
        Ok(query.query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?)
    }

    /// One projection for Planner. Never load titles, prompts, or run errors.
    pub fn progress_threads(&self) -> Result<Vec<ProgressThread>> {
        let conn = self.reader();
        let mut query = conn.prepare(
            "SELECT t.id, t.project_id, t.updated_at,
              (SELECT r.state FROM runs r WHERE r.thread_id = t.id
               ORDER BY r.started_at DESC, r.id DESC LIMIT 1)
             FROM threads t JOIN projects p ON p.id = t.project_id
             WHERE t.archived_at IS NULL AND t.scratch = 0
               AND p.scratch = 0 AND p.removed_at IS NULL",
        )?;
        let rows = query.query_map([], |row| {
            Ok(ProgressThread {
                id: row.get(0)?,
                project_id: row.get(1)?,
                updated_at: row.get(2)?,
                last_run_state: row
                    .get::<_, Option<String>>(3)?
                    .map(|s| parse_wire(3, s))
                    .transpose()?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
