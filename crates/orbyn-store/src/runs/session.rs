//! Engine session, turn, handoff, and compactable history tracking for runs.

use rusqlite::{OptionalExtension, params};

use super::lifecycle::guard_active;
use crate::Store;
use crate::error::{CoreError, Result};

impl Store {
    pub fn set_engine_session(&self, run_id: &str, session: &str) -> Result<()> {
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE threads SET engine_session = ?2 WHERE id = ?1
                   AND engine = (SELECT engine FROM runs WHERE id = ?3)",
                params![guard.thread_id, session, run_id],
            )?;
            // A turn belongs to the session it was taken in.
            tx.execute(
                "UPDATE runs SET engine_turn = CASE WHEN engine_session IS ?2
                     THEN engine_turn ELSE NULL END, engine_session = ?2 WHERE id = ?1",
                params![run_id, session],
            )?;
            Ok(())
        })
    }

    /// The engine's own id for the turn this run started. The first one stays.
    pub fn set_engine_turn(&self, run_id: &str, turn: &str) -> Result<()> {
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE runs SET engine_turn = ?2 WHERE id = ?1 AND engine_turn IS NULL",
                params![run_id, turn],
            )?;
            Ok(())
        })
    }

    /// The session and turn to revert natively to undo `run` and every later run:
    /// only while the thread still speaks in the session that run used, on the
    /// same engine, with no handoff waiting, and when an earlier run spoke in that
    /// session too. A session's first run may have carried a handoff, which a
    /// revert to nothing would lose.
    pub fn native_revert_point(
        &self,
        thread_id: &str,
        run_id: &str,
    ) -> Result<Option<(String, String)>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT r.engine_session, r.engine_turn FROM runs r
                   JOIN threads t ON t.id = r.thread_id
                  WHERE r.id = ?2 AND r.thread_id = ?1 AND t.engine = r.engine
                    AND t.handoff IS NULL AND r.engine_turn IS NOT NULL
                    AND t.engine_session = r.engine_session
                    AND EXISTS (SELECT 1 FROM runs p WHERE p.thread_id = r.thread_id
                        AND p.engine_session = r.engine_session
                        AND p.rowid < r.rowid)",
                params![thread_id, run_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    /// The session and optional turn id to pass to `EngineDriver::fork_session`.
    /// Returns `Ok(None)` when the parent thread has no active native session, has a pending
    /// handoff, or when `run_id` cannot be mapped cleanly to a turn in that session.
    pub fn native_fork_point(
        &self,
        thread_id: &str,
        run_id: Option<&str>,
        before: bool,
    ) -> Result<Option<(String, Option<String>)>> {
        let conn = self.reader();
        let thread: Option<(String, Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT engine, engine_session, handoff FROM threads WHERE id = ?1",
                [thread_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((_engine, Some(session), None)) = thread else {
            return Ok(None);
        };
        let Some(run_id) = run_id else {
            return Ok(Some((session, None)));
        };
        let turn: Option<Option<String>> = if before {
            conn.query_row(
                "SELECT p.engine_turn
                   FROM runs p
                   JOIN threads t ON t.id = p.thread_id
                  WHERE p.thread_id = ?1
                    AND p.engine = t.engine
                    AND p.engine_session = t.engine_session
                    AND p.rowid < (SELECT r.rowid FROM runs r WHERE r.id = ?2 AND r.thread_id = ?1)
                  ORDER BY p.rowid DESC
                  LIMIT 1",
                params![thread_id, run_id],
                |row| row.get(0),
            )
            .optional()?
        } else {
            conn.query_row(
                "SELECT r.engine_turn
                   FROM runs r
                   JOIN threads t ON t.id = r.thread_id
                  WHERE r.id = ?2
                    AND r.thread_id = ?1
                    AND r.engine = t.engine
                    AND r.engine_session = t.engine_session",
                params![thread_id, run_id],
                |row| row.get(0),
            )
            .optional()?
        };
        Ok(turn.flatten().map(|turn| (session, Some(turn))))
    }

    /// Returns `true` when `thread_id` has an engine session or at least one run
    /// (in any state) whose prompt does not parse as `RunKind::Compact`.
    pub fn has_compactable_history(&self, thread_id: &str) -> Result<bool> {
        let conn = self.reader();
        let has_session: bool = conn
            .query_row(
                "SELECT engine_session IS NOT NULL FROM threads WHERE id = ?1",
                [thread_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))?;
        if has_session {
            return Ok(true);
        }
        let mut statement = conn.prepare(
            "SELECT tm.text
             FROM runs r
             LEFT JOIN thread_messages tm
               ON tm.thread_id = r.thread_id
              AND tm.run_key = r.id
              AND tm.message_id = r.id || ':prompt'
             WHERE r.thread_id = ?1",
        )?;
        let mut rows = statement.query([thread_id])?;
        while let Some(row) = rows.next()? {
            let prompt: Option<String> = row.get(0)?;
            if prompt.as_deref().is_some_and(|text| {
                crate::util::primitives::run_types::RunKind::parse(text)
                    != crate::util::primitives::run_types::RunKind::Compact
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn run_owns_engine(&self, run: &str) -> Result<bool> {
        Ok(self.reader().query_row(
            "SELECT t.engine = r.engine FROM runs r JOIN threads t ON t.id = r.thread_id WHERE r.id = ?1",
            [run],
            |row| row.get(0),
        )?)
    }

    pub fn run_engine_session(&self, run: &str) -> Result<Option<String>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT t.engine_session FROM runs r JOIN threads t ON t.id = r.thread_id WHERE r.id = ?1 AND t.engine = r.engine",
                [run],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn run_handoff(&self, run: &str) -> Result<Option<String>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT CASE WHEN t.engine = r.engine THEN t.handoff ELSE r.preparation_handoff END FROM runs r JOIN threads t ON t.id = r.thread_id WHERE r.id = ?1",
                [run],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn set_run_handoff(&self, run: &str, handoff: &str) -> Result<()> {
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run)?;
            let stopped: bool = tx.query_row(
                "SELECT stop_requested FROM runs WHERE id = ?1",
                [run],
                |row| row.get(0),
            )?;
            if stopped {
                return Err(CoreError::RunClosed);
            }
            let changed = tx.execute(
                "UPDATE threads SET handoff = ?2, engine_session = NULL WHERE id = ?1 AND engine = (SELECT engine FROM runs WHERE id = ?3)",
                params![guard.thread_id, handoff, run],
            )?;
            if changed != 1 {
                return Err(CoreError::StaleOwner);
            }
            Self::forget_active_session_watermark(tx, &guard.thread_id)
        })
    }

    /// Effective model recorded when the thread's current engine session last started.
    /// Returns `None` when no `engine.selection` has been logged since the last session boundary.
    pub fn last_session_model(&self, thread_id: &str) -> Result<Option<Option<String>>> {
        let row: Option<(String, Option<String>)> = self
            .reader()
            .query_row(
                "SELECT json_extract(event, '$.name'), json_extract(event, '$.value.model')
                 FROM thread_events
                 WHERE thread_id = ?1
                   AND json_extract(event, '$.name') IN (
                       'engine.selection',
                       'engine.switched',
                       'engine.session_lost',
                       'engine.session_rotated',
                       'engine.session_restarted'
                   )
                 ORDER BY seq DESC
                 LIMIT 1",
                [thread_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((name, model)) if name == "engine.selection" => Some(model),
            _ => None,
        })
    }

    /// The run on `thread` that started last before `run`.
    /// The last `engine.selection` record sent for a thread on `engine` (a base engine or an
    /// instance id): the effective model, effort and options the last actual turn received.
    pub fn last_engine_selection(
        &self,
        engine: &str,
    ) -> Result<Option<orbyn_contracts::ModelSelection>> {
        let row: Option<String> = self
            .reader()
            .query_row(
                "SELECT json_extract(e.event, '$.value')
                 FROM thread_events e JOIN threads t ON t.id = e.thread_id
                 WHERE t.engine = ?1 AND json_extract(e.event, '$.name') = 'engine.selection'
                 ORDER BY e.ts DESC, e.seq DESC LIMIT 1",
                [engine],
                |row| row.get(0),
            )
            .optional()?;
        Ok(row.and_then(|text| serde_json::from_str(&text).ok()))
    }

    pub fn previous_run(&self, thread: &str, run: &str) -> Result<Option<String>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT id FROM runs WHERE thread_id = ?1 AND id <> ?2 AND started_at <= (SELECT started_at FROM runs WHERE id = ?2) ORDER BY started_at DESC, id DESC LIMIT 1",
                params![thread, run],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn engine_session(&self, thread_id: &str) -> Result<Option<String>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT engine_session FROM threads WHERE id = ?1",
                [thread_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }

    /// A fresh start must not find the rejected session again through the
    /// transition policy. Keep other providers' history for engine switches.
    pub(crate) fn forget_active_session_watermark(
        tx: &rusqlite::Transaction<'_>,
        thread_id: &str,
    ) -> Result<()> {
        tx.execute(
            "DELETE FROM provider_thread_sessions
             WHERE thread_id = ?1 AND engine = (SELECT engine FROM threads WHERE id = ?1)",
            [thread_id],
        )?;
        Ok(())
    }

    /// Clears a thread's saved engine session so its next turn starts a fresh provider session
    /// without replaying an unanswered failed prompt.
    pub fn clear_engine_session(&self, thread_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET engine_session = NULL WHERE id = ?1",
                [thread_id],
            )?;
            Self::forget_active_session_watermark(tx, thread_id)
        })?;
        let _ = self.note_thread_event(
            thread_id,
            "engine.session_restarted",
            serde_json::json!({ "reason": "crew_retry_clean_session" }),
        );
        Ok(())
    }
}
