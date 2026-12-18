//! Chief checkpoint requests for running goal workers: one durable row per requested quiet/stall
//! episode of one attempt, with the worker's observed acknowledgement (never inferred from
//! elapsed time). The request note is bounded and already validated by the caller.

use rusqlite::{OptionalExtension, Row, params};

use super::Store;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

/// Longest Chief note accepted for one checkpoint request.
pub const CHECKPOINT_NOTE_CHARS: usize = 500;
/// Most checkpoint requests one parent conversation read returns.
pub const CHECKPOINT_REQUESTS_LIMIT: usize = 500;

/// A checkpoint request before it is stored. The store fills `id` and `requested_at`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCrewCheckpointRequest<'a> {
    pub parent_thread_id: &'a str,
    pub project_id: &'a str,
    /// Goal/step for a goal attempt; both None for a non-goal channel worker.
    pub goal_id: Option<&'a str>,
    pub step_id: Option<&'a str>,
    pub task_id: &'a str,
    pub bot_id: &'a str,
    pub worker_thread_id: &'a str,
    /// Deterministic episode key: same attempt + same quiet/stall episode = one request.
    pub episode_key: &'a str,
    /// `stuck_quiet` | `possible_stall` | `repeated_failure`.
    pub episode_kind: &'a str,
    pub note: Option<&'a str>,
    /// `chief` for the goal's lead; `stall` for the bounded automatic owner.
    pub requested_by: &'a str,
    /// Newest worker event sequence at request time; only later events can acknowledge.
    pub event_marker: i64,
}

/// One durable checkpoint request row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrewCheckpointRequest {
    pub id: String,
    pub parent_thread_id: String,
    pub project_id: String,
    pub goal_id: Option<String>,
    pub step_id: Option<String>,
    pub task_id: String,
    pub bot_id: String,
    pub worker_thread_id: String,
    pub episode_key: String,
    pub episode_kind: String,
    pub note: Option<String>,
    pub requested_by: String,
    pub requested_at: String,
    pub event_marker: i64,
    pub acknowledged_at: Option<String>,
    pub acknowledged_by: Option<String>,
}

const COLUMNS: &str = "id, parent_thread_id, project_id, goal_id, step_id, task_id, bot_id, \
    worker_thread_id, episode_key, episode_kind, note, requested_by, requested_at, event_marker, \
    acknowledged_at, acknowledged_by";

fn row(row: &Row<'_>) -> rusqlite::Result<CrewCheckpointRequest> {
    Ok(CrewCheckpointRequest {
        id: row.get("id")?,
        parent_thread_id: row.get("parent_thread_id")?,
        project_id: row.get("project_id")?,
        goal_id: row.get("goal_id")?,
        step_id: row.get("step_id")?,
        task_id: row.get("task_id")?,
        bot_id: row.get("bot_id")?,
        worker_thread_id: row.get("worker_thread_id")?,
        episode_key: row.get("episode_key")?,
        episode_kind: row.get("episode_kind")?,
        note: row.get("note")?,
        requested_by: row.get("requested_by")?,
        requested_at: row.get("requested_at")?,
        event_marker: row.get("event_marker")?,
        acknowledged_at: row.get("acknowledged_at")?,
        acknowledged_by: row.get("acknowledged_by")?,
    })
}

fn read_one(conn: &rusqlite::Connection, id: &str) -> Result<Option<CrewCheckpointRequest>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM crew_checkpoint_requests WHERE id = ?1"),
            params![id],
            row,
        )
        .optional()?)
}

fn read_episode(
    conn: &rusqlite::Connection,
    task_id: &str,
    episode_key: &str,
) -> Result<Option<CrewCheckpointRequest>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM crew_checkpoint_requests WHERE task_id = ?1 AND episode_key = ?2"
            ),
            params![task_id, episode_key],
            row,
        )
        .optional()?)
}

fn checked_field<'a>(value: &'a str, field: &str) -> Result<&'a str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!(
            "checkpoint {field} cannot be empty"
        )));
    }
    Ok(trimmed)
}

impl Store {
    /// Records a checkpoint request for one attempt's quiet/stall episode. The unique key is
    /// `(task_id, episode_key)`: a repeat returns the existing row with `false`, so the caller can
    /// dedupe without delivering the ask twice.
    pub fn record_crew_checkpoint_request(
        &self,
        input: &NewCrewCheckpointRequest<'_>,
    ) -> Result<(CrewCheckpointRequest, bool)> {
        let parent_thread_id = checked_field(input.parent_thread_id, "parent thread")?;
        let project_id = checked_field(input.project_id, "project")?;
        let goal_id = match input.goal_id {
            Some(goal) => Some(checked_field(goal, "goal")?),
            None => None,
        };
        let step_id = match input.step_id {
            Some(step) => Some(checked_field(step, "step")?),
            None => None,
        };
        if goal_id.is_some() != step_id.is_some() {
            return Err(CoreError::Invalid(
                "checkpoint goal and step must be both present (goal attempt) or both absent (non-goal channel task)".into(),
            ));
        }
        let task_id = checked_field(input.task_id, "attempt")?;
        let bot_id = checked_field(input.bot_id, "bot")?;
        let worker_thread_id = checked_field(input.worker_thread_id, "worker thread")?;
        let episode_key = checked_field(input.episode_key, "episode key")?;
        let requested_by = checked_field(input.requested_by, "requester")?;
        let episode_kind = checked_field(input.episode_kind, "episode kind")?;
        if !matches!(
            episode_kind,
            "stuck_quiet" | "possible_stall" | "repeated_failure"
        ) {
            return Err(CoreError::Invalid(
                "checkpoint episode kind must be stuck_quiet, possible_stall or repeated_failure"
                    .into(),
            ));
        }
        if input.event_marker < 0 {
            return Err(CoreError::Invalid(
                "checkpoint event marker cannot be negative".into(),
            ));
        }
        let note = input.note.map(str::trim).filter(|note| !note.is_empty());
        if note.is_some_and(|note| note.chars().count() > CHECKPOINT_NOTE_CHARS) {
            return Err(CoreError::Invalid(format!(
                "checkpoint note accepts at most {CHECKPOINT_NOTE_CHARS} characters"
            )));
        }
        self.commit(|tx, _| {
            if let Some(existing) = read_episode(tx, task_id, episode_key)? {
                return Ok((existing, false));
            }
            let id = new_id();
            let requested_at = now();
            tx.execute(
                "INSERT INTO crew_checkpoint_requests
                 (id, parent_thread_id, project_id, goal_id, step_id, task_id, bot_id,
                  worker_thread_id, episode_key, episode_kind, note, requested_by, requested_at,
                  event_marker)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    id,
                    parent_thread_id,
                    project_id,
                    goal_id,
                    step_id,
                    task_id,
                    bot_id,
                    worker_thread_id,
                    episode_key,
                    episode_kind,
                    note,
                    requested_by,
                    requested_at,
                    input.event_marker,
                ],
            )?;
            let created = read_one(tx, &id)?
                .ok_or_else(|| CoreError::NotFound("crew checkpoint request".into()))?;
            Ok((created, true))
        })
    }

    /// One checkpoint request by id.
    pub fn crew_checkpoint_request(&self, id: &str) -> Result<Option<CrewCheckpointRequest>> {
        read_one(&self.reader(), id)
    }

    /// The request for one attempt's episode, when it was already made.
    pub fn crew_checkpoint_request_for_episode(
        &self,
        task_id: &str,
        episode_key: &str,
    ) -> Result<Option<CrewCheckpointRequest>> {
        read_episode(&self.reader(), task_id, episode_key)
    }

    /// Every checkpoint request for one parent conversation, oldest first (bounded).
    pub fn crew_checkpoint_requests(
        &self,
        parent_thread_id: &str,
    ) -> Result<Vec<CrewCheckpointRequest>> {
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM crew_checkpoint_requests WHERE parent_thread_id = ?1
             ORDER BY requested_at ASC, rowid ASC LIMIT ?2"
        ))?;
        let rows = statement.query_map(
            params![parent_thread_id, CHECKPOINT_REQUESTS_LIMIT as i64],
            row,
        )?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Pending checkpoint requests for one parent conversation, oldest first (bounded).
    pub fn pending_crew_checkpoint_requests(
        &self,
        parent_thread_id: &str,
    ) -> Result<Vec<CrewCheckpointRequest>> {
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM crew_checkpoint_requests
             WHERE parent_thread_id = ?1 AND acknowledged_at IS NULL
             ORDER BY requested_at ASC, rowid ASC LIMIT ?2"
        ))?;
        let rows = statement.query_map(
            params![parent_thread_id, CHECKPOINT_REQUESTS_LIMIT as i64],
            row,
        )?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Pending checkpoint requests for one worker thread, newest first: the ask still actionable in
    /// the worker's context.
    pub fn pending_crew_checkpoint_requests_for_worker(
        &self,
        worker_thread_id: &str,
    ) -> Result<Vec<CrewCheckpointRequest>> {
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM crew_checkpoint_requests
             WHERE worker_thread_id = ?1 AND acknowledged_at IS NULL
             ORDER BY requested_at DESC, rowid DESC LIMIT ?2"
        ))?;
        let rows = statement.query_map(
            params![worker_thread_id, CHECKPOINT_REQUESTS_LIMIT as i64],
            row,
        )?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Records the worker's observed acknowledgement. Returns `false` when the request was already
    /// acknowledged or does not exist; the first observation wins and is never overwritten.
    pub fn acknowledge_crew_checkpoint_request(
        &self,
        id: &str,
        acknowledged_at: &str,
        acknowledged_by: &str,
    ) -> Result<bool> {
        let acknowledged_by = checked_field(acknowledged_by, "acknowledgement kind")?;
        if !matches!(acknowledged_by, "report" | "progress") {
            return Err(CoreError::Invalid(
                "checkpoint acknowledgement kind must be report or progress".into(),
            ));
        }
        let acknowledged_at = checked_field(acknowledged_at, "acknowledgement time")?;
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_checkpoint_requests
                 SET acknowledged_at = ?2, acknowledged_by = ?3
                 WHERE id = ?1 AND acknowledged_at IS NULL",
                params![id, acknowledged_at, acknowledged_by],
            )?;
            Ok(changed == 1)
        })
    }

    /// Removes a request that could not be delivered, so the Chief may ask again.
    pub fn delete_crew_checkpoint_request(&self, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM crew_checkpoint_requests WHERE id = ?1",
                params![id],
            )?;
            Ok(())
        })
    }
}
