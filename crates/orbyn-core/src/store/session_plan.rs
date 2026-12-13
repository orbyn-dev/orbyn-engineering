//! Immutable session plans. Each thread owns one revision sequence across detach and reattach.
mod continuation;
pub(super) mod receipt;
mod search;

use std::collections::HashSet;

use orbyn_contracts::{SessionPlan, SessionPlanState, SessionPlanSummary, UpdateSessionPlan};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::Store;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

fn validate(plan: &SessionPlan) -> Result<()> {
    if plan.title.trim().is_empty() || plan.title.chars().count() > 200 {
        return Err(CoreError::Invalid(
            "Use a plan title of 1 to 200 characters.".into(),
        ));
    }
    if plan.markdown.len() > 64 * 1024 || plan.constraints.len() > 2 * 1024 {
        return Err(CoreError::Invalid(
            "Keep the plan within 64 KiB and constraints within 2 KiB.".into(),
        ));
    }
    if plan.steps.len() > 100 {
        return Err(CoreError::Invalid("Use up to 100 plan steps.".into()));
    }
    let mut ids = HashSet::new();
    for step in &plan.steps {
        if step.id.trim().is_empty() || step.id.chars().count() > 64 || !ids.insert(&step.id) {
            return Err(CoreError::Invalid(
                "Use unique step IDs of 1 to 64 characters.".into(),
            ));
        }
        if step.title.trim().is_empty() || step.title.chars().count() > 300 {
            return Err(CoreError::Invalid(
                "Use a step title of 1 to 300 characters.".into(),
            ));
        }
    }
    Ok(())
}

// Keep a single revision sequence across projects. A move closes the prior
// binding, even if a subsequent move would return it to its original project.
// Even a pending first attach needs to become stale. An empty ID marks a move
// before any plan existed and is omitted from the visible revision history.
pub(super) fn detach_for_move(tx: &Transaction<'_>, thread: &str, target: &str) -> Result<()> {
    tx.execute(
        "UPDATE session_plan_continuations SET revoked = 1
         WHERE (source_thread_id = ?1 OR target_thread_id = ?1) AND project_id <> ?2",
        params![thread, target],
    )?;
    tx.execute(
        "INSERT INTO session_plan_revisions (thread_id, revision, project_id, plan_id, payload, created_at)
         SELECT t.id, COALESCE(r.revision, 0) + 1, ?2, COALESCE(r.plan_id, ''), NULL, ?3
         FROM threads t LEFT JOIN session_plan_revisions r ON t.id = r.thread_id
         WHERE t.id = ?1 AND t.project_id <> ?2
         ORDER BY r.revision DESC LIMIT 1",
        params![thread, target, now()],
    )?;
    Ok(())
}

// Read scope and revisions in one SQLite snapshot. A thread that moved projects must
// never silently inherit the old plan or look like a never-bound thread.
fn read(conn: &Connection, thread: &str, limit: i64) -> Result<(String, Vec<SessionPlanState>)> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.project_id, r.project_id, r.revision, r.payload
         FROM threads t LEFT JOIN session_plan_revisions r ON r.thread_id = t.id
           AND (?2 = 1 OR (r.project_id = t.project_id AND r.plan_id <> ''))
         WHERE t.id = ?1
         ORDER BY r.revision DESC LIMIT ?2",
    )?;
    let mut rows = stmt.query(params![thread, limit])?;
    let mut states = Vec::new();
    let mut project = None;
    while let Some(row) = rows.next()? {
        let current: String = row.get(0)?;
        if let Some(revision) = row.get::<_, Option<u32>>(2)? {
            if current != row.get::<_, String>(1)? {
                return Err(CoreError::NotFound("session plan".into()));
            }
            let payload: Option<String> = row.get(3)?;
            states.push(SessionPlanState {
                revision,
                plan: payload.as_deref().map(serde_json::from_str).transpose()?,
            });
        }
        project = Some(current);
    }
    Ok((
        project.ok_or_else(|| CoreError::NotFound("thread".into()))?,
        states,
    ))
}

pub(super) fn latest(conn: &Connection, thread: &str) -> Result<(String, SessionPlanState)> {
    let (project, mut states) = read(conn, thread, 1)?;
    Ok((
        project,
        states.pop().unwrap_or(SessionPlanState {
            revision: 0,
            plan: None,
        }),
    ))
}

impl Store {
    /// Return only overview metadata for the current project's active root sessions.
    /// Select the newest revision before excluding tombstones so detached plans stay hidden.
    pub fn project_session_plans(&self, project: &str) -> Result<Vec<SessionPlanSummary>> {
        self.project(project)?;
        let conn = self.reader();
        let mut stmt = conn.prepare_cached(
            "SELECT r.thread_id, r.plan_id, r.revision, json_extract(r.payload, '$.title'),
                    (SELECT COUNT(*) FROM json_each(r.payload, '$.steps') AS step
                     WHERE json_extract(step.value, '$.completed') = 1),
                    json_array_length(r.payload, '$.steps'), r.created_at
             FROM threads t JOIN projects p ON p.id = t.project_id
             JOIN session_plan_revisions r ON r.thread_id = t.id AND r.project_id = t.project_id
             WHERE t.project_id = ?1 AND p.removed_at IS NULL AND t.archived_at IS NULL
               AND t.scratch = 0 AND t.parent_thread_id IS NULL
               AND r.revision = (SELECT MAX(v.revision) FROM session_plan_revisions v WHERE v.thread_id = t.id)
               AND r.payload IS NOT NULL
             ORDER BY r.created_at DESC, r.thread_id",
        )?;
        let rows = stmt.query_map([project], |row| {
            Ok(SessionPlanSummary {
                thread_id: row.get(0)?,
                plan_id: row.get(1)?,
                revision: row.get(2)?,
                title: row.get(3)?,
                completed_steps: row.get(4)?,
                total_steps: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn session_plan(&self, thread: &str) -> Result<SessionPlanState> {
        Ok(latest(&self.reader(), thread)?.1)
    }

    pub fn session_plan_history(&self, thread: &str) -> Result<Vec<SessionPlanState>> {
        Ok(read(&self.reader(), thread, -1)?.1)
    }

    pub fn update_session_plan(
        &self,
        thread: &str,
        update: &UpdateSessionPlan,
    ) -> Result<SessionPlanState> {
        self.commit(|tx, _| {
            let (project, previous) = latest(tx, thread)?;
            let removed: Option<String> = tx
                .query_row(
                    "SELECT name FROM projects WHERE id = ?1 AND removed_at IS NOT NULL",
                    [&project],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(name) = removed {
                return Err(CoreError::ProjectRemoved(name));
            }
            if previous.revision != update.expected_revision {
                return Err(CoreError::SessionPlanConflict);
            }
            let revision = previous.revision.checked_add(1).ok_or(CoreError::SessionPlanConflict)?;
            let mut plan = update.plan.clone();
            let plan_id = match (previous.plan, &mut plan) {
                (None, Some(next)) if next.id.is_empty() => {
                    next.id = new_id();
                    next.id.clone()
                }
                (Some(old), Some(next)) if old.id == next.id => old.id,
                (Some(old), None) => old.id,
                (None, None) => return Err(CoreError::Invalid("There is no plan to detach.".into())),
                _ => return Err(CoreError::SessionPlanConflict),
            };
            if let Some(next) = &plan {
                validate(next)?;
            }
            let payload = plan.as_ref().map(serde_json::to_string).transpose()?;
            tx.execute(
                "INSERT INTO session_plan_revisions (thread_id, revision, project_id, plan_id, payload, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![thread, revision, project, plan_id, payload, now()],
            )?;
            Ok(SessionPlanState { revision, plan })
        })
    }
}

#[cfg(test)]
mod tests;
