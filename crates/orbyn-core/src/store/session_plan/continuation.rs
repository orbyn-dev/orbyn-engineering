//! One checkpoint per source revision, independent progress after the copy.
use super::{Store, latest, validate};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};
use orbyn_contracts::{ContinueSessionPlan, SessionPlanContinuation, Thread};
use rusqlite::{Connection, OptionalExtension, params};

fn links(
    conn: &Connection,
    thread: &str,
    revision: Option<u32>,
) -> Result<Vec<SessionPlanContinuation>> {
    // A destination is not a foreign key: its deletion consumes the one-shot
    // operation permanently. Both endpoints must still belong to this project.
    let mut stmt = conn.prepare_cached(
        "SELECT c.source_thread_id, c.source_plan_id, c.source_revision,
                c.target_thread_id, c.target_plan_id, c.created_at
         FROM session_plan_continuations c
         JOIN threads s ON s.id=c.source_thread_id AND s.project_id=c.project_id
         JOIN threads t ON t.id=c.target_thread_id AND t.project_id=c.project_id
         JOIN projects p ON p.id=c.project_id AND p.removed_at IS NULL AND p.trusted=1 AND p.scratch=0
         WHERE c.revoked=0 AND s.scratch=0 AND t.scratch=0 AND (c.source_thread_id=?1 OR c.target_thread_id=?1)
           AND (?2 IS NULL OR (c.source_thread_id=?1 AND c.source_revision=?2))
         ORDER BY c.created_at DESC, c.source_revision DESC",
    )?;
    let rows = stmt.query_map(params![thread, revision], |row| {
        Ok(SessionPlanContinuation {
            source_thread_id: row.get(0)?,
            source_plan_id: row.get(1)?,
            source_revision: row.get(2)?,
            target_thread_id: row.get(3)?,
            target_plan_id: row.get(4)?,
            created_at: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

impl Store {
    pub fn session_plan_continuations(&self, thread: &str) -> Result<Vec<SessionPlanContinuation>> {
        let conn = self.reader();
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1)",
            [thread],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(CoreError::NotFound("thread".into()));
        }
        links(&conn, thread, None)
    }

    pub(crate) fn continue_session_plan(
        &self,
        source: &Thread,
        request: &ContinueSessionPlan,
    ) -> Result<SessionPlanContinuation> {
        self.commit(|tx, _| {
            let (project, state) = latest(tx, &source.id)?;
            let mut plan = state.plan.filter(|p| {
                project == source.project_id && p.id == request.plan_id && state.revision == request.expected_revision
            }).ok_or(CoreError::SessionPlanConflict)?;
            // Recheck the engine and project used by Core, and resolve the root
            // inside the same transaction. Never inherit a checkout or child context.
            let (root, trusted): (String, bool) = tx.query_row(
                "SELECT p.path, p.trusted FROM threads t JOIN projects p ON p.id=t.project_id
                 WHERE t.id=?1 AND t.project_id=?2 AND t.engine=?3
                   AND t.scratch=0 AND t.archived_at IS NULL AND t.parent_thread_id IS NULL
                   AND t.removed_project_name IS NULL AND p.removed_at IS NULL AND p.scratch=0
                   AND NOT EXISTS(SELECT 1 FROM crew_runs WHERE worker_thread_id=t.id)",
                params![source.id, project, source.engine], |r| Ok((r.get(0)?, r.get(1)?)),
            ).optional()?.ok_or_else(|| CoreError::Invalid("Continue a plan from an active Solo project session.".into()))?;
            if !trusted {
                return Err(CoreError::FolderUntrusted);
            }
            let consumed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM session_plan_continuations
                    WHERE source_thread_id=?1 AND source_revision=?2)",
                params![source.id, state.revision], |r| r.get(0),
            )?;
            if consumed {
                return links(tx, &source.id, Some(state.revision))?.pop().ok_or(CoreError::SessionPlanConflict);
            }
            validate(&plan)?;
            super::acceptance::prepare_continuation(&mut plan);
            let link = SessionPlanContinuation {
                source_thread_id: source.id.clone(),
                source_plan_id: plan.id.clone(),
                source_revision: state.revision,
                target_thread_id: new_id(),
                target_plan_id: new_id(),
                created_at: now(),
            };
            plan.id.clone_from(&link.target_plan_id);
            // No externally supplied destination. Never copy a session token,
            // permission grant, private messages, task ownership or setup commands.
            tx.execute(
                "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at, position, permission_mode)
                 VALUES (?1, ?2, 'Plan continuation', ?3, ?4, ?5, ?5,
                   (SELECT COALESCE(MIN(position), 0)-1 FROM threads), 'supervised')",
                params![link.target_thread_id, project, source.engine, root, link.created_at],
            )?;
            tx.execute(
                "INSERT INTO session_plan_revisions(thread_id, revision, project_id, plan_id, payload, created_at)
                 VALUES (?1, 1, ?2, ?3, ?4, ?5)",
                params![link.target_thread_id, project, link.target_plan_id, serde_json::to_string(&plan)?, link.created_at],
            )?;
            tx.execute(
                "INSERT INTO session_plan_continuations
                 (source_thread_id, source_revision, source_plan_id, project_id, target_thread_id, target_plan_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![source.id, state.revision, link.source_plan_id, project, link.target_thread_id, link.target_plan_id, link.created_at],
            )?;
            Ok(link)
        })
    }
}
