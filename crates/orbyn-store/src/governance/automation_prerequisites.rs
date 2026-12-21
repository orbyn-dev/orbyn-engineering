//! Persistence for scheduled-task prerequisite baselines and next-eligible run timestamps.

use rusqlite::{OptionalExtension, params};

use crate::Store;
use crate::error::Result;

/// A task's run history keeps this many rows.
pub(super) const MAX_TASK_RUNS: i64 = 50;

impl Store {
    /// Reads the last recorded prerequisite baseline state for `task_id`.
    pub fn task_prerequisite_state(&self, task_id: &str) -> Result<Option<String>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT prerequisite_state FROM scheduled_tasks WHERE id = ?1",
                [task_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Updates the persisted prerequisite baseline state for `task_id`.
    pub fn set_task_prerequisite_state(&self, task_id: &str, state: Option<&str>) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE scheduled_tasks SET prerequisite_state = ?2 WHERE id = ?1",
                params![task_id, state],
            )?;
            Ok(())
        })
    }

    /// Settles a firing begun with `begin_task_run`, recording its outcome, optional
    /// reason, and the task's next eligible run timestamp.
    pub fn finish_task_run_with_next(
        &self,
        id: &str,
        thread_id: Option<&str>,
        queued_id: Option<&str>,
        status: &str,
        error: Option<&str>,
        next_run_at: Option<&str>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE task_runs
                 SET thread_id = ?2, queued_id = ?3, status = ?4, error = ?5, next_run_at = ?6
                 WHERE id = ?1",
                params![id, thread_id, queued_id, status, error, next_run_at],
            )?;
            Ok(())
        })
    }

    /// Notes one finished firing with its next eligible run timestamp.
    pub fn record_task_run_with_next(
        &self,
        task_id: &str,
        source: &str,
        thread_id: Option<&str>,
        status: &str,
        error: Option<&str>,
        next_run_at: Option<&str>,
    ) -> Result<()> {
        self.record_task_row(
            &crate::util::new_id(),
            task_id,
            source,
            thread_id,
            status,
            error,
            next_run_at,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_task_row(
        &self,
        id: &str,
        task_id: &str,
        source: &str,
        thread_id: Option<&str>,
        status: &str,
        error: Option<&str>,
        next_run_at: Option<&str>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO task_runs (id, task_id, source, started_at, started_unix,
                    thread_id, status, error, next_run_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    task_id,
                    source,
                    crate::util::now(),
                    crate::util::unix_now(),
                    thread_id,
                    status,
                    error,
                    next_run_at
                ],
            )?;
            tx.execute(
                "DELETE FROM task_runs WHERE task_id = ?1 AND id NOT IN
                    (SELECT id FROM task_runs WHERE task_id = ?1
                     ORDER BY started_unix DESC, rowid DESC LIMIT ?2)",
                params![task_id, MAX_TASK_RUNS],
            )?;
            Ok(())
        })
    }
}
