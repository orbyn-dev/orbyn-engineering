//! Durable idempotency index for keyed `crew_delegate` dispatch intents (Order 4 Slice C).
//!
//! This is a tiny bounded mapping from a canonical dispatch key to the real task created for it.
//! It is not a scheduler, task ledger, usage ledger or receipt. Rows are pruned by age and by a
//! per-project cap at reservation time; after pruning, a retransmission is treated as new.

use rusqlite::{OptionalExtension, params};

use super::Store;
use crate::error::Result;

/// Maximum dispatch keys retained per project; oldest rows are pruned at reservation time.
pub const MAX_DISPATCH_KEYS_PER_PROJECT: i64 = 4_096;
/// Dispatch keys older than this are pruned at reservation time (7 days).
pub const DISPATCH_KEY_RETENTION_SECS: i64 = 7 * 24 * 60 * 60;
/// A reservation is an in-flight process for this long before a missing task can be recovered.
pub const DISPATCH_ORPHAN_GRACE_SECS: i64 = 60;

/// Result of atomically reserving a dispatch key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DispatchReservation {
    /// This call owns the key and may create `task_id`.
    Reserved,
    /// The key already maps to an existing task; callers must not create or enqueue anything.
    Existing { task_id: String, created_at: i64 },
}

/// One durable dispatch-intent row (read-only inspection/tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchIntentRecord {
    pub dispatch_key: String,
    pub project_id: String,
    pub thread_id: String,
    pub task_id: String,
    pub goal_id: Option<String>,
    pub step_id: Option<String>,
    pub bot_id: String,
    pub created_at: i64,
}

fn prune_project_tx(tx: &rusqlite::Transaction<'_>, project_id: &str, now: i64) -> Result<()> {
    let cutoff = now.saturating_sub(DISPATCH_KEY_RETENTION_SECS);
    tx.execute(
        "DELETE FROM crew_dispatch_intents WHERE project_id = ?1 AND created_at < ?2",
        params![project_id, cutoff],
    )?;
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM crew_dispatch_intents WHERE project_id = ?1",
        [project_id],
        |row| row.get(0),
    )?;
    if count >= MAX_DISPATCH_KEYS_PER_PROJECT {
        let excess = count - MAX_DISPATCH_KEYS_PER_PROJECT + 1;
        tx.execute(
            "DELETE FROM crew_dispatch_intents WHERE dispatch_key IN (
                SELECT dispatch_key FROM crew_dispatch_intents
                WHERE project_id = ?1
                ORDER BY created_at ASC, rowid ASC
                LIMIT ?2
            )",
            params![project_id, excess],
        )?;
    }
    Ok(())
}

impl Store {
    /// Atomically reserves `dispatch_key` for a new real task, or returns the prior task.
    ///
    /// A caller that receives [`DispatchReservation::Reserved`] owns the key and must release it
    /// if dispatch fails before the task exists. Retention is bounded per project (7 days or
    /// `MAX_DISPATCH_KEYS_PER_PROJECT` rows, oldest first) inside this same immediate transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn reserve_crew_dispatch(
        &self,
        dispatch_key: &str,
        project_id: &str,
        thread_id: &str,
        task_id: &str,
        goal_id: Option<&str>,
        step_id: Option<&str>,
        bot_id: &str,
        now: i64,
    ) -> Result<DispatchReservation> {
        let task_id = task_id.to_owned();
        self.commit(|tx, _| {
            let existing = tx
                .query_row(
                    "SELECT task_id, created_at FROM crew_dispatch_intents WHERE dispatch_key = ?1",
                    [dispatch_key],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
                )
                .optional()?;
            if let Some((prior_task_id, created_at)) = existing {
                return Ok(DispatchReservation::Existing {
                    task_id: prior_task_id,
                    created_at,
                });
            }
            prune_project_tx(tx, project_id, now)?;
            tx.execute(
                "INSERT INTO crew_dispatch_intents
                 (dispatch_key, project_id, thread_id, task_id, goal_id, step_id, bot_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![dispatch_key, project_id, thread_id, task_id, goal_id, step_id, bot_id, now],
            )?;
            Ok(DispatchReservation::Reserved)
        })
    }

    /// Atomically replaces a stale reservation whose task is missing (crash recovery).
    ///
    /// If the key currently maps to `stale_task_id`, it is re-pointed to `task_id` and the call
    /// gets `Reserved`. If it already maps to another task, that task is returned as `Existing`.
    /// If the row disappeared, a new reservation is inserted. This keeps two recoverers from
    /// both creating a task for one key.
    #[allow(clippy::too_many_arguments)]
    pub fn recover_crew_dispatch(
        &self,
        dispatch_key: &str,
        stale_task_id: &str,
        project_id: &str,
        thread_id: &str,
        task_id: &str,
        goal_id: Option<&str>,
        step_id: Option<&str>,
        bot_id: &str,
        now: i64,
    ) -> Result<DispatchReservation> {
        let task_id = task_id.to_owned();
        self.commit(|tx, _| {
            let existing = tx
                .query_row(
                    "SELECT task_id, created_at FROM crew_dispatch_intents WHERE dispatch_key = ?1",
                    [dispatch_key],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
                )
                .optional()?;
            match existing {
                Some((current_task_id, created_at)) if current_task_id != stale_task_id => {
                    Ok(DispatchReservation::Existing {
                        task_id: current_task_id,
                        created_at,
                    })
                }
                Some(_) => {
                    tx.execute(
                        "UPDATE crew_dispatch_intents
                         SET task_id = ?2, thread_id = ?3, goal_id = ?4, step_id = ?5, bot_id = ?6, created_at = ?7
                         WHERE dispatch_key = ?1 AND task_id = ?8",
                        params![dispatch_key, task_id, thread_id, goal_id, step_id, bot_id, now, stale_task_id],
                    )?;
                    Ok(DispatchReservation::Reserved)
                }
                None => {
                    prune_project_tx(tx, project_id, now)?;
                    tx.execute(
                        "INSERT INTO crew_dispatch_intents
                         (dispatch_key, project_id, thread_id, task_id, goal_id, step_id, bot_id, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![dispatch_key, project_id, thread_id, task_id, goal_id, step_id, bot_id, now],
                    )?;
                    Ok(DispatchReservation::Reserved)
                }
            }
        })
    }

    /// Deletes a reservation only when it still maps to `task_id` (failure cleanup).
    pub fn release_crew_dispatch(&self, dispatch_key: &str, task_id: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let deleted = tx.execute(
                "DELETE FROM crew_dispatch_intents WHERE dispatch_key = ?1 AND task_id = ?2",
                params![dispatch_key, task_id],
            )?;
            Ok(deleted == 1)
        })
    }

    /// Reads one dispatch-intent row for diagnostics and tests.
    pub fn crew_dispatch_intent(&self, dispatch_key: &str) -> Result<Option<DispatchIntentRecord>> {
        let conn = self.reader();
        Ok(conn
            .query_row(
                "SELECT dispatch_key, project_id, thread_id, task_id, goal_id, step_id, bot_id, created_at
                 FROM crew_dispatch_intents WHERE dispatch_key = ?1",
                [dispatch_key],
                |row| {
                    Ok(DispatchIntentRecord {
                        dispatch_key: row.get(0)?,
                        project_id: row.get(1)?,
                        thread_id: row.get(2)?,
                        task_id: row.get(3)?,
                        goal_id: row.get(4)?,
                        step_id: row.get(5)?,
                        bot_id: row.get(6)?,
                        created_at: row.get(7)?,
                    })
                },
            )
            .optional()?)
    }

    /// Counts retained dispatch keys for one project (bounded-retention tests).
    pub fn crew_dispatch_intent_count(&self, project_id: &str) -> Result<i64> {
        let conn = self.reader();
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM crew_dispatch_intents WHERE project_id = ?1",
            [project_id],
            |row| row.get(0),
        )?)
    }
}
