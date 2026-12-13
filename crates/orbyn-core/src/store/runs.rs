//! Run lifecycle writes. Every transition is a compare-and-set on the previous
//! state and the owner epoch, so a late event or a stale process cannot move a run.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    AgUiEvent, Approval, ApprovalState, Run, RunState, ThreadEvent, ThreadItemRecord, ThreadUsage,
};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::approvals::{activity_event, add_run_wait, approval_row};
use super::{Appended, AuditRecord, Store, insert_audit, insert_event, run_row, wire_name};
use crate::agents::driver::ItemRecord;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

const RUN_COLUMNS: &str = "id, thread_id, state, error, started_at, ended_at";

pub struct Admission<'a> {
    pub thread_id: &'a str,
    pub prompt: &'a str,
    pub actor: &'a str,
}

pub(crate) struct WriterRecoveryInput {
    pub prompt: String,
    pub attachments: Vec<String>,
    pub session: String,
    pub engine: String,
    pub latest_seq: i64,
    pub exclude_runs: Vec<String>,
}

/// What startup recovery changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    pub interrupted_runs: usize,
    pub expired_approvals: usize,
    /// Someone had already pressed stop, so these ended cancelled.
    pub stopped_runs: usize,
    /// Admitted runs whose message never reached an engine, now back in the queue.
    pub returned_messages: usize,
    /// Threads whose run a dead process left mid-work.
    pub interrupted_threads: Vec<String>,
}

/// The owner and state read inside the writing transaction.
pub(super) struct Guard {
    pub thread_id: String,
    pub state: RunState,
}

/// Rejects a write from a non-owner or against a finished run.
pub(super) fn guard_active(tx: &Transaction<'_>, epoch: &str, run_id: &str) -> Result<Guard> {
    let row: Option<(String, String, String)> = tx
        .query_row(
            "SELECT thread_id, state, owner_epoch FROM runs WHERE id = ?1",
            [run_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (thread_id, state, owner) = row.ok_or_else(|| CoreError::NotFound("run".into()))?;
    let state: RunState = super::parse_wire(1, state)?;
    if state.is_terminal() {
        return Err(CoreError::RunClosed);
    }
    if owner != epoch {
        return Err(CoreError::StaleOwner);
    }
    Ok(Guard { thread_id, state })
}

pub(super) fn set_state(
    tx: &Transaction<'_>,
    run_id: &str,
    from: RunState,
    to: RunState,
) -> Result<()> {
    let changed = tx.execute(
        "UPDATE runs SET state = ?2 WHERE id = ?1 AND state = ?3",
        params![run_id, wire_name(to)?, wire_name(from)?],
    )?;
    if changed == 0 {
        return Err(CoreError::InvalidTransition {
            from: wire_name(from)?,
            to: wire_name(to)?,
        });
    }
    Ok(())
}

fn clear_handoff_for_run(tx: &Transaction<'_>, thread_id: &str, run: &str) -> Result<()> {
    tx.execute("UPDATE threads SET handoff = NULL WHERE id = ?1 AND engine = (SELECT engine FROM runs WHERE id = ?2)", params![thread_id, run])?;
    tx.execute(
        "UPDATE runs SET preparation_handoff = NULL WHERE id = ?1",
        [run],
    )?;
    Ok(())
}

impl Store {
    /// Read the failed run's own input, never a nearby message from another run.
    pub(crate) fn writer_recovery_input(
        &self,
        thread: &str,
        failed: &str,
        engine: &str,
    ) -> Result<WriterRecoveryInput> {
        let conn = self.reader();
        let (session, error, latest_seq): (String, String, i64) = conn
            .query_row(
                "SELECT t.engine_session, r.error,
               t.next_seq-1
             FROM runs r JOIN threads t ON t.id = r.thread_id
             WHERE r.id = ?2 AND r.thread_id = ?1 AND r.state = 'failed' AND r.engine_turn IS NULL
               AND r.engine = ?3 AND t.engine = r.engine AND t.engine_session IS NOT NULL
               AND r.id = (SELECT id FROM runs WHERE thread_id = ?1 ORDER BY rowid DESC LIMIT 1)",
                params![thread, failed, engine],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| {
                CoreError::Invalid("This run is no longer available for recovery.".into())
            })?;
        let legacy = format!("thread {session} already has an active writer");
        if !error.starts_with("Codex session busy: ") && error != legacy {
            return Err(CoreError::Invalid(
                "This run did not fail because its Codex session was busy.".into(),
            ));
        }
        let mut statement =
            conn.prepare("SELECT event FROM thread_events WHERE run_id = ?1 ORDER BY seq")?;
        let rows = statement.query_map([failed], |row| row.get::<_, String>(0))?;
        let mut prompt = None;
        let mut attachments = Vec::new();
        for row in rows {
            let event: AgUiEvent = serde_json::from_str(&row?)?;
            match event {
                AgUiEvent::TextMessageContent { message_id, delta }
                    if message_id == format!("{failed}:prompt") =>
                {
                    prompt.get_or_insert_with(String::new).push_str(&delta);
                }
                AgUiEvent::Custom { name, value } if name == "user.attachments" => {
                    let sent = value
                        .get("attachments")
                        .and_then(Value::as_array)
                        .ok_or_else(|| {
                            CoreError::Invalid(
                                "The original attachments cannot be recovered.".into(),
                            )
                        })?;
                    for attachment in sent {
                        let id = attachment
                            .get("id")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                CoreError::Invalid(
                                    "The original attachments cannot be recovered.".into(),
                                )
                            })?;
                        attachments.push(id.to_owned());
                    }
                }
                _ => {}
            }
        }
        let prompt = prompt.ok_or_else(|| {
            CoreError::Invalid("The original message cannot be recovered.".into())
        })?;
        let mut exclude_runs = vec![failed.to_owned()];
        let mut previous = conn.prepare("SELECT r.id, r.error,
            (SELECT json_extract(event, '$.delta') FROM thread_events
             WHERE run_id = r.id AND json_extract(event, '$.type') = 'TEXT_MESSAGE_CONTENT'
               AND json_extract(event, '$.messageId') = r.id || ':prompt' LIMIT 1), r.state, r.engine_turn
            FROM runs r WHERE r.thread_id = ?1 AND r.rowid < (SELECT rowid FROM runs WHERE id = ?2)
            ORDER BY r.rowid DESC")?;
        let prior = previous.query_map(params![thread, failed], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in prior {
            let (id, prior_error, prior_prompt, state, turn) = row?;
            let busy = prior_error
                .as_deref()
                .is_some_and(|e| e.starts_with("Codex session busy: ") || e == legacy);
            if !busy
                || state != "failed"
                || turn.is_some()
                || prior_prompt.as_deref() != Some(prompt.as_str())
            {
                break;
            }
            exclude_runs.push(id);
        }
        Ok(WriterRecoveryInput {
            prompt,
            attachments,
            session,
            engine: engine.to_owned(),
            latest_seq,
            exclude_runs,
        })
    }

    /// Fence the failed run and its session in the same transaction as admission.
    pub(crate) fn admit_writer_recovery(
        &self,
        thread: &str,
        failed: &str,
        input: &WriterRecoveryInput,
        actor: &str,
    ) -> Result<Run> {
        self.run_changed(self.commit(|tx, appended| {
            let unchanged: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs r JOIN threads t ON t.id = r.thread_id
                 WHERE r.id = ?2 AND r.thread_id = ?1 AND r.state = 'failed' AND r.engine_turn IS NULL
                   AND r.engine = ?5 AND t.engine = r.engine AND t.engine_session = ?3
                   AND t.next_seq - 1 = ?4
                   AND r.id = (SELECT id FROM runs WHERE thread_id = ?1 ORDER BY rowid DESC LIMIT 1))",
                params![thread, failed, input.session, input.latest_seq, input.engine], |row| row.get(0))?;
            if !unchanged { return Err(CoreError::StaleOwner); }
            let run = admit_in(tx, appended, &self.epoch, &Admission { thread_id: thread, prompt: &input.prompt, actor })?;
            tx.execute("UPDATE runs SET crew_note = (SELECT crew_note FROM runs WHERE id = ?2) WHERE id = ?1", params![run.id, failed])?;
            Ok(run)
        }))
    }
    /// Makes the run durable before any process exists. The partial unique
    /// index, not a prior read, is what makes the second admission lose.
    pub fn admit_run(&self, admission: Admission<'_>) -> Result<Run> {
        self.run_changed(
            self.commit(|tx, appended| admit_in(tx, appended, &self.epoch, &admission)),
        )
    }

    pub fn run(&self, id: &str) -> Result<Run> {
        self.reader()
            .query_row(
                &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?1"),
                [id],
                run_row,
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("run".into()))
    }

    /// Whether the run was admitted from a message Crew queued for a lead: a task's result, a
    /// review, or a start it refused. Such a run is judged by what the lead leaves behind, not by
    /// what it says; the person did not send the prompt.
    pub fn run_is_crew_note(&self, run_id: &str) -> Result<bool> {
        Ok(self
            .reader()
            .query_row(
                "SELECT crew_note != 0 FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    pub fn mark_starting(&self, run_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            set_state(tx, run_id, RunState::Admitted, RunState::Starting)
        })
    }

    /// `starting -> running`. An engine can ask for approval before this runs,
    /// which already advanced the state, so an already-started run is left alone.
    pub fn mark_running(&self, run_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            match guard.state {
                RunState::Starting => set_state(tx, run_id, RunState::Starting, RunState::Running),
                RunState::Running | RunState::AwaitingApproval => Ok(()),
                other => Err(CoreError::InvalidTransition {
                    from: wire_name(other)?,
                    to: wire_name(RunState::Running)?,
                }),
            }
        })
    }

    /// Appends an engine event for a live run owned by this process.
    pub fn append_run_event(&self, run_id: &str, event: &AgUiEvent) -> Result<ThreadEvent> {
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            insert_event(tx, appended, &guard.thread_id, Some(run_id), event)
        })
    }

    /// Appends an event that belongs to the thread rather than to one run, such as a
    /// steer's mark after its message moved to the queue.
    pub fn append_thread_event(&self, thread_id: &str, event: &AgUiEvent) -> Result<ThreadEvent> {
        self.commit(|tx, appended| insert_event(tx, appended, thread_id, None, event))
    }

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
    pub(crate) fn native_revert_point(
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
    pub(crate) fn native_fork_point(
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

    /// Keeps an engine item for the inspector. Later reports replace earlier ones.
    pub fn record_item(&self, run_id: &str, item: &ItemRecord) -> Result<()> {
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "INSERT INTO thread_items (thread_id, item_id, run_id, kind, raw, exit_code, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (thread_id, item_id) DO UPDATE SET run_id = excluded.run_id,
                    kind = excluded.kind, raw = excluded.raw, exit_code = excluded.exit_code,
                    updated_at = excluded.updated_at",
                params![
                    guard.thread_id,
                    item.id,
                    run_id,
                    item.kind,
                    item.raw.to_string(),
                    item.exit_code,
                    now()
                ],
            )?;
            Ok(())
        })
    }

    pub fn items(&self, thread_id: &str, limit: u32) -> Result<Vec<ThreadItemRecord>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT * FROM thread_items WHERE thread_id = ?1 ORDER BY updated_at DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![thread_id, limit.min(1000)], item_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The raw items of one run, oldest first.
    pub fn run_items(&self, thread_id: &str, run_id: &str) -> Result<Vec<ThreadItemRecord>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT * FROM thread_items WHERE thread_id = ?1 AND run_id = ?2 ORDER BY updated_at, item_id",
        )?;
        let rows = statement.query_map([thread_id, run_id], item_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn item(&self, thread_id: &str, item_id: &str) -> Result<ThreadItemRecord> {
        self.reader()
            .query_row(
                "SELECT * FROM thread_items WHERE thread_id = ?1 AND item_id = ?2",
                [thread_id, item_id],
                item_row,
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("item".into()))
    }

    pub fn record_usage(&self, run_id: &str, usage: &ThreadUsage) -> Result<()> {
        let text = serde_json::to_string(usage)?;
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE threads SET usage = ?2 WHERE id = ?1",
                params![guard.thread_id, text],
            )?;
            tx.execute(
                "UPDATE runs SET usage = ?2 WHERE id = ?1",
                params![run_id, text],
            )?;
            Ok(())
        })
    }

    /// Updates only `threads.usage`, leaving `runs.usage` untouched.
    pub fn set_thread_usage(&self, thread_id: &str, usage: Option<&ThreadUsage>) -> Result<()> {
        let text = usage.map(serde_json::to_string).transpose()?;
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE threads SET usage = ?2 WHERE id = ?1",
                params![thread_id, text],
            )?;
            if changed == 0 {
                return Err(CoreError::NotFound("thread".into()));
            }
            Ok(())
        })
    }

    /// Records `usage` on the run row only, leaving `threads.usage` untouched.
    pub fn record_run_usage_only(&self, run_id: &str, usage: &ThreadUsage) -> Result<()> {
        let text = serde_json::to_string(usage)?;
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE runs SET usage = ?2 WHERE id = ?1",
                params![run_id, text],
            )?;
            Ok(())
        })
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
                crate::agents::driver::RunKind::parse(text)
                    != crate::agents::driver::RunKind::Compact
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Cumulative token counts across all runs on `thread_id` that recorded usage.
    pub fn thread_cumulative_tokens(&self, thread_id: &str) -> Result<CumulativeTokens> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT engine, engine_session, usage FROM runs
             WHERE thread_id = ?1 AND usage IS NOT NULL
             ORDER BY rowid ASC",
        )?;
        let mut rows = statement.query([thread_id])?;
        let mut acc = ThreadTokenAcc::default();
        while let Some(row) = rows.next()? {
            let engine: String = row.get(0)?;
            let engine_session: Option<String> = row.get(1)?;
            let raw: String = row.get(2)?;
            if let Ok(usage) = serde_json::from_str::<ThreadUsage>(&raw) {
                acc.push(&engine, engine_session, &usage);
            }
        }
        Ok(acc.finish())
    }

    /// Batch cumulative token counts for `thread_ids`, keyed by `thread_id`.
    pub fn threads_cumulative_tokens(
        &self,
        thread_ids: &[String],
    ) -> Result<BTreeMap<String, CumulativeTokens>> {
        if thread_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut unique: Vec<&str> = Vec::with_capacity(thread_ids.len());
        let mut seen = BTreeSet::new();
        for id in thread_ids {
            if seen.insert(id.as_str()) {
                unique.push(id.as_str());
            }
        }
        let conn = self.reader();
        let mut accs: BTreeMap<String, ThreadTokenAcc> = BTreeMap::new();
        for chunk in unique.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut statement = conn.prepare(&format!(
                "SELECT thread_id, engine, engine_session, usage FROM runs
                 WHERE thread_id IN ({marks}) AND usage IS NOT NULL
                 ORDER BY rowid ASC"
            ))?;
            let mut rows = statement.query(rusqlite::params_from_iter(chunk.iter().copied()))?;
            while let Some(row) = rows.next()? {
                let thread_id: String = row.get(0)?;
                let engine: String = row.get(1)?;
                let engine_session: Option<String> = row.get(2)?;
                let raw: String = row.get(3)?;
                if let Ok(usage) = serde_json::from_str::<ThreadUsage>(&raw) {
                    accs.entry(thread_id)
                        .or_default()
                        .push(&engine, engine_session, &usage);
                }
            }
        }
        Ok(accs
            .into_iter()
            .map(|(thread_id, acc)| (thread_id, acc.finish()))
            .collect())
    }

    pub fn usage(&self, thread_id: &str) -> Result<Option<ThreadUsage>> {
        let text: Option<String> = self
            .reader()
            .query_row(
                "SELECT usage FROM threads WHERE id = ?1",
                [thread_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    pub(crate) fn run_owns_engine(&self, run: &str) -> Result<bool> {
        Ok(self.reader().query_row("SELECT t.engine = r.engine FROM runs r JOIN threads t ON t.id = r.thread_id WHERE r.id = ?1", [run], |row| row.get(0))?)
    }

    pub(crate) fn run_engine_session(&self, run: &str) -> Result<Option<String>> {
        Ok(self.reader().query_row("SELECT t.engine_session FROM runs r JOIN threads t ON t.id = r.thread_id WHERE r.id = ?1 AND t.engine = r.engine", [run], |row| row.get(0)).optional()?.flatten())
    }

    pub(crate) fn run_handoff(&self, run: &str) -> Result<Option<String>> {
        Ok(self.reader().query_row("SELECT CASE WHEN t.engine = r.engine THEN t.handoff ELSE r.preparation_handoff END FROM runs r JOIN threads t ON t.id = r.thread_id WHERE r.id = ?1", [run], |row| row.get(0)).optional()?.flatten())
    }

    pub(crate) fn set_run_handoff(&self, run: &str, handoff: &str) -> Result<()> {
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run)?;
            let stopped: bool = tx.query_row("SELECT stop_requested FROM runs WHERE id = ?1", [run], |row| row.get(0))?;
            if stopped { return Err(CoreError::RunClosed); }
            let changed = tx.execute("UPDATE threads SET handoff = ?2, engine_session = NULL WHERE id = ?1 AND engine = (SELECT engine FROM runs WHERE id = ?3)", params![guard.thread_id, handoff, run])?;
            if changed != 1 { return Err(CoreError::StaleOwner); }
            Ok(())
        })
    }

    /// Effective model recorded when the thread's current engine session last started.
    /// Returns `None` when no `engine.selection` has been logged since the last session boundary.
    pub(crate) fn last_session_model(&self, thread_id: &str) -> Result<Option<Option<String>>> {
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
    pub(crate) fn previous_run(&self, thread: &str, run: &str) -> Result<Option<String>> {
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

    /// Clears a thread's saved engine session so its next turn starts a fresh provider session
    /// without replaying an unanswered failed prompt.
    pub(crate) fn clear_engine_session(&self, thread_id: &str) -> Result<()> {
        self.writer().execute(
            "UPDATE threads SET engine_session = NULL WHERE id = ?1",
            [thread_id],
        )?;
        let _ = self.note_thread_event(
            thread_id,
            "engine.session_restarted",
            serde_json::json!({ "reason": "crew_retry_clean_session" }),
        );
        Ok(())
    }

    /// Ends a run. Pending approvals expire in the same transaction, so there is
    /// no instant at which a decision can land on a finished run.
    pub fn finish_run(
        &self,
        run_id: &str,
        to: RunState,
        error: Option<&str>,
    ) -> Result<(Run, Vec<Approval>)> {
        self.finish_run_with_sign_in(run_id, to, error, None)
    }

    /// The failure note is committed with the terminal result: sign-in guidance
    /// and the stable code the outcome carries. It is omitted when a saved stop
    /// makes that result cancellation instead.
    pub(crate) fn finish_run_with_sign_in(
        &self,
        run_id: &str,
        to: RunState,
        error: Option<&str>,
        failure_note: Option<&Value>,
    ) -> Result<(Run, Vec<Approval>)> {
        self.run_changed(self.finish_run_unannounced(run_id, to, error, failure_note))
    }

    fn finish_run_unannounced(
        &self,
        run_id: &str,
        to: RunState,
        error: Option<&str>,
        failure_note: Option<&Value>,
    ) -> Result<(Run, Vec<Approval>)> {
        if !matches!(
            to,
            RunState::Completed | RunState::Failed | RunState::Cancelled
        ) {
            return Err(CoreError::InvalidTransition {
                from: "active".into(),
                to: wire_name(to)?,
            });
        }
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            let failure_code = failure_note
                .and_then(|note| note.get("code"))
                .and_then(Value::as_str);
            let stopped: bool = tx.query_row(
                "SELECT stop_requested FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )?;
            // The same writer orders stop acceptance and terminal commit. A
            // startup error or completed engine cannot overwrite an accepted stop.
            let (to, error) = if stopped {
                (RunState::Cancelled, None)
            } else {
                (to, error)
            };
            if to == RunState::Completed {
                clear_handoff_for_run(tx, &guard.thread_id, run_id)?;
            }
            if to == RunState::Failed
                && let Some(note) = failure_note
                && note.get("command").is_some()
            {
                insert_event(
                    tx,
                    appended,
                    &guard.thread_id,
                    None,
                    &AgUiEvent::Custom {
                        name: "engine.sign_in_required".into(),
                        value: note.clone(),
                    },
                )?;
            }
            close_run(
                tx,
                appended,
                run_id,
                &guard.thread_id,
                to,
                error,
                failure_code,
                "system:run",
            )
        })
    }

    /// Fences every run a dead process owned. Called once at startup, before
    /// this process admits anything.
    pub fn recover(&self) -> Result<Recovery> {
        self.commit(|tx, appended| {
            let mut statement = tx.prepare(&format!(
                "SELECT id, thread_id, state, stop_requested FROM runs
                 WHERE state IN {} AND owner_epoch <> ?1",
                super::ACTIVE_STATES
            ))?;
            let orphans = statement
                .query_map([&self.epoch], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(statement);
            let mut recovery = Recovery::default();
            for (run_id, thread_id, state, stopped) in orphans {
                close_open_tools(tx, appended, &run_id, &thread_id)?;
                let preparation: Option<String> = tx.query_row("SELECT name FROM thread_setup WHERE thread_id = ?1 AND run_id = ?2 AND (status = 'preparing' OR (status = 'running' AND wait_for_exit = 1))", params![thread_id, run_id], |row| row.get(0)).optional()?;
                let preparation = preparation.filter(|_| !stopped);
                if preparation.is_some() {
                    tx.execute("UPDATE thread_setup SET owner_epoch = ?2, status = 'failed', exit_code = NULL WHERE thread_id = ?1", params![thread_id, self.epoch])?;
                }
                let unsent = !stopped && preparation.is_none() && state == wire_name(RunState::Admitted)?;
                let preparation_message = preparation.map(|name| format!("Setup script {name} did not finish successfully."));
                let (to, message) = match (stopped, unsent) {
                    (true, _) => (RunState::Cancelled, None),
                    (_, true) => (
                        RunState::Interrupted,
                        Some("Orbyn stopped before this message reached the engine."),
                    ),
                    _ => (
                        RunState::Interrupted,
                        Some("Orbyn stopped while this run was active."),
                    ),
                };
                let (to, message) = if let Some(message) = preparation_message.as_deref() { (RunState::Failed, Some(message)) } else { (to, message) };
                let (_, expired) = close_run(
                    tx,
                    appended,
                    &run_id,
                    &thread_id,
                    to,
                    message,
                    None,
                    "system:recovery",
                )?;
                if stopped {
                    recovery.stopped_runs += 1;
                } else {
                    recovery.interrupted_runs += 1;
                    if !unsent {
                        recovery.interrupted_threads.push(thread_id.clone());
                    }
                }
                recovery.expired_approvals += expired.len();
                if unsent && return_message(tx, &run_id, &thread_id)? {
                    recovery.returned_messages += 1;
                }
            }
            Ok(recovery)
        })
    }

    /// Records a stop before anything is signalled, so a process that dies in between
    /// still reads as a stop and not as a crash that interrupted the work.
    pub fn request_stop(&self, run_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            tx.execute("UPDATE runs SET stop_requested = 1 WHERE id = ?1", [run_id])?;
            Ok(())
        })
    }

    pub fn active_runs(&self) -> Result<Vec<Run>> {
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM runs WHERE state IN {}",
            super::ACTIVE_STATES
        ))?;
        let rows = statement.query_map([], run_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The id and engine of every run that has not ended.
    pub fn active_run_engines(&self) -> Result<Vec<(String, String)>> {
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT id, engine FROM runs WHERE state IN {}",
            super::ACTIVE_STATES
        ))?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Threads flagged unread that are still in the list: not archived.
    pub fn unread_threads(&self) -> Result<usize> {
        let count: i64 = self.reader().query_row(
            "SELECT COUNT(*) FROM threads WHERE unread = 1 AND archived_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    pub fn active_runs_for_engine(&self, engine: &str) -> Result<i64> {
        Ok(self.reader().query_row(
            &format!(
                "SELECT COUNT(*) FROM runs WHERE engine = ?1 AND state IN {}",
                super::ACTIVE_STATES
            ),
            [engine],
            |row| row.get(0),
        )?)
    }
}

fn item_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ThreadItemRecord> {
    let raw: String = row.get("raw")?;
    Ok(ThreadItemRecord {
        item_id: row.get("item_id")?,
        run_id: row.get("run_id")?,
        kind: row.get("kind")?,
        raw: super::parse_json(4, &raw)?,
        exit_code: row.get("exit_code")?,
        updated_at: row.get("updated_at")?,
    })
}

/// Every event a run logged, oldest first.
fn events_of_run(tx: &Transaction<'_>, run_id: &str) -> Result<Vec<AgUiEvent>> {
    let mut statement =
        tx.prepare("SELECT event FROM thread_events WHERE run_id = ?1 ORDER BY seq")?;
    let rows = statement.query_map([run_id], |row| row.get::<_, String>(0))?;
    let mut events = Vec::new();
    for text in rows {
        events.push(serde_json::from_str(&text?)?);
    }
    Ok(events)
}

/// A tool the dead process left open would show as running forever.
fn close_open_tools(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    run_id: &str,
    thread_id: &str,
) -> Result<()> {
    let mut open: Vec<String> = Vec::new();
    for event in events_of_run(tx, run_id)? {
        match event {
            AgUiEvent::ToolCallStart { tool_call_id, .. } => open.push(tool_call_id),
            AgUiEvent::ToolCallEnd { tool_call_id }
            | AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                open.retain(|id| *id != tool_call_id);
            }
            _ => {}
        }
    }
    for tool_call_id in open {
        for event in [
            AgUiEvent::ToolCallEnd {
                tool_call_id: tool_call_id.clone(),
            },
            AgUiEvent::ToolCallResult {
                message_id: new_id(),
                tool_call_id,
                content: "Interrupted before a result.".to_owned(),
                role: Some("tool".to_owned()),
            },
        ] {
            insert_event(tx, appended, thread_id, Some(run_id), &event)?;
        }
    }
    Ok(())
}

/// Puts a message that never reached an engine back at the front of a held queue, so
/// what was typed is neither lost nor sent again without someone choosing to. Its
/// attachment ids went with the queue row; the files stay on the thread.
fn return_message(tx: &Transaction<'_>, run_id: &str, thread_id: &str) -> Result<bool> {
    let wanted = format!("{run_id}:prompt");
    let prompt = events_of_run(tx, run_id)?
        .into_iter()
        .find_map(|event| match event {
            AgUiEvent::TextMessageContent { message_id, delta } if message_id == wanted => {
                Some(delta)
            }
            _ => None,
        });
    let Some(prompt) = prompt else {
        return Ok(false);
    };
    tx.execute(
        "INSERT INTO queued_messages (id, thread_id, prompt, attachment_ids, held, urgent, created_at)
         VALUES (?1, ?2, ?3, '[]', 1, 1, ?4)",
        params![new_id(), thread_id, prompt, now()],
    )?;
    Ok(true)
}

pub(super) fn admit_in(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    epoch: &str,
    admission: &Admission<'_>,
) -> Result<Run> {
    admit_in_for_engine(tx, appended, epoch, admission, None)
}

/// The preparation retry owns an immutable provider choice; thread preferences
/// remain the owner's current selection.
pub(super) fn admit_in_for_engine(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    epoch: &str,
    admission: &Admission<'_>,
    captured_engine: Option<&str>,
) -> Result<Run> {
    let &Admission {
        thread_id,
        prompt,
        actor,
    } = admission;
    let row: Option<(String, bool, bool)> = tx
        .query_row(
            "SELECT threads.engine, projects.trusted, threads.archived_at IS NOT NULL
             FROM threads JOIN projects ON projects.id = threads.project_id
             WHERE threads.id = ?1",
            [thread_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (engine, trusted, archived) = row.ok_or_else(|| CoreError::NotFound("thread".into()))?;
    if !trusted {
        return Err(CoreError::FolderUntrusted);
    }
    if archived {
        return Err(CoreError::ThreadArchived);
    }
    if actor.starts_with("system:") && super::setup::failed(tx, thread_id)? {
        return Err(CoreError::Invalid(
            "Project setup did not finish successfully.".into(),
        ));
    }
    let engine = captured_engine.unwrap_or(&engine).to_owned();
    // Your own message wakes the thread and restores it to active work.
    tx.execute(
        "UPDATE threads SET snoozed_until = NULL, settled_at = NULL, settle_hold = 0, woke_at = NULL
         WHERE id = ?1",
        [thread_id],
    )?;
    super::threads::clear_limit(tx, thread_id)?;
    if !admission.actor.starts_with("system:") {
        tx.execute(
            "UPDATE threads SET resume_tries = 0 WHERE id = ?1",
            [thread_id],
        )?;
    }
    let run = Run {
        id: new_id(),
        thread_id: thread_id.to_owned(),
        state: RunState::Admitted,
        error: None,
        started_at: now(),
        ended_at: None,
    };
    let inserted = tx.execute(
        "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            run.id,
            run.thread_id,
            engine,
            wire_name(run.state)?,
            epoch,
            run.started_at
        ],
    );
    match inserted {
        Err(rusqlite::Error::SqliteFailure(failure, _))
            if failure.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            return Err(CoreError::ThreadBusy);
        }
        other => other?,
    };
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: "run.admit".into(),
            target: engine,
            decision: None,
            source: "user".into(),
            thread_id: Some(run.thread_id.clone()),
            run_id: Some(run.id.clone()),
            detail: json!({ "prompt_bytes": prompt.len() }),
        },
    )?;
    let events = [
        AgUiEvent::RunStarted {
            thread_id: run.thread_id.clone(),
            run_id: run.id.clone(),
        },
        AgUiEvent::TextMessageStart {
            message_id: format!("{}:prompt", run.id),
            role: "user".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: format!("{}:prompt", run.id),
            delta: prompt.to_owned(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: format!("{}:prompt", run.id),
        },
    ];
    for event in &events {
        insert_event(tx, appended, thread_id, Some(&run.id), event)?;
    }
    super::setup::capture_input(tx, &run, prompt, &[])?;
    Ok(run)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the terminal record is built from the run's own identity and outcome; a struct would only rename them"
)]
fn close_run(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    run_id: &str,
    thread_id: &str,
    to: RunState,
    error: Option<&str>,
    code: Option<&str>,
    actor: &str,
) -> Result<(Run, Vec<Approval>)> {
    let expired = expire_pending(tx, appended, run_id, thread_id, actor)?;
    super::questions::expire_questions(tx, appended, run_id, actor)?;
    // A stop, failure or crash keeps queued work from starting on its own, except
    // a message whose send-now caused the stop.
    if to != RunState::Completed {
        let preparation =
            to == RunState::Failed && super::setup::owns_failure(tx, thread_id, run_id)?;
        tx.execute(
            "UPDATE queued_messages SET preparation_run_id = CASE WHEN ?2 AND held = 0 THEN ?3 WHEN ?2 THEN preparation_run_id ELSE NULL END, held = 1 WHERE thread_id = ?1 AND urgent = 0",
            params![thread_id, preparation, run_id],
        )?;
    }
    // An answer or a failure ends a snooze early.
    super::threads::wake_early(tx, thread_id)?;
    let target = wire_name(to)?;
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: "run.finish".into(),
            target,
            decision: None,
            source: "system".into(),
            thread_id: Some(thread_id.to_owned()),
            run_id: Some(run_id.to_owned()),
            detail: error.map_or(Value::Null, |message| json!({ "error": message })),
        },
    )?;
    tx.execute(
        "UPDATE runs SET state = ?2, error = ?3, ended_at = ?4 WHERE id = ?1",
        params![run_id, wire_name(to)?, error, now()],
    )?;
    let event = match to {
        RunState::Completed => AgUiEvent::RunFinished {
            thread_id: thread_id.to_owned(),
            run_id: run_id.to_owned(),
            outcome: Some(json!({ "type": "success" })),
        },
        RunState::Cancelled => AgUiEvent::RunFinished {
            thread_id: thread_id.to_owned(),
            run_id: run_id.to_owned(),
            outcome: Some(json!({ "type": "cancelled" })),
        },
        RunState::Interrupted => AgUiEvent::RunError {
            message: error.unwrap_or("Run interrupted.").to_owned(),
            code: Some("interrupted".into()),
        },
        _ => AgUiEvent::RunError {
            message: error.unwrap_or("The engine failed.").to_owned(),
            code: Some(if super::setup::owns_failure(tx, thread_id, run_id)? {
                let captured: bool = tx.query_row("SELECT script IS NOT NULL AND run_id = ?2 FROM thread_setup WHERE thread_id = ?1", params![thread_id, run_id], |row| row.get(0))?;
                if captured { "workspace_preparation_failed" } else { "workspace_preparation_unavailable" }
            } else { code.unwrap_or("engine_failed") }.into()),
        },
    };
    insert_event(tx, appended, thread_id, Some(run_id), &event)?;
    let run = tx.query_row(
        &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?1"),
        [run_id],
        run_row,
    )?;
    Ok((run, expired))
}

fn expire_pending(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    run_id: &str,
    thread_id: &str,
    actor: &str,
) -> Result<Vec<Approval>> {
    let mut statement = tx.prepare(
        "SELECT * FROM approvals WHERE run_id = ?1 AND state = 'pending' ORDER BY created_at",
    )?;
    let pending = statement
        .query_map([run_id], approval_row)?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    let mut expired = Vec::with_capacity(pending.len());
    for (mut approval, target) in pending {
        let stamp = now();
        tx.execute(
            "UPDATE approvals SET state = 'expired', decided_by = ?2, decided_at = ?3
             WHERE id = ?1 AND state = 'pending'",
            params![approval.id, actor, stamp],
        )?;
        approval.state = ApprovalState::Expired;
        approval.decided_by = Some(actor.to_owned());
        approval.decided_at = Some(stamp);
        add_run_wait(tx, &approval);
        insert_audit(
            tx,
            &AuditRecord {
                actor: actor.to_owned(),
                action: "approval.expire".into(),
                target,
                decision: Some(orbyn_contracts::PolicyEffect::Deny),
                source: "system".into(),
                thread_id: Some(thread_id.to_owned()),
                run_id: Some(run_id.to_owned()),
                detail: json!({ "approval_id": approval.id }),
            },
        )?;
        insert_event(
            tx,
            appended,
            thread_id,
            Some(run_id),
            &activity_event(&approval)?,
        )?;
        expired.push(approval);
    }
    Ok(expired)
}

/// Cumulative token counts aggregated across the runs of a thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CumulativeTokens {
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub tokens_cached: Option<u64>,
    pub tokens_total: Option<u64>,
}

fn add_opt_u64(acc: &mut Option<u64>, val: Option<u64>) {
    if let Some(val) = val {
        *acc = Some(acc.unwrap_or(0).saturating_add(val));
    }
}

fn add_tokens(acc: &mut CumulativeTokens, delta: CumulativeTokens) {
    add_opt_u64(&mut acc.tokens_in, delta.tokens_in);
    add_opt_u64(&mut acc.tokens_out, delta.tokens_out);
    add_opt_u64(&mut acc.tokens_cached, delta.tokens_cached);
    add_opt_u64(&mut acc.tokens_total, delta.tokens_total);
}

fn extract_run_tokens(engine: &str, usage: &ThreadUsage) -> CumulativeTokens {
    let raw = &usage.raw;
    if engine == "codex" && raw.pointer("/total").is_some() {
        return CumulativeTokens {
            tokens_in: raw.pointer("/total/inputTokens").and_then(Value::as_u64),
            tokens_out: raw.pointer("/total/outputTokens").and_then(Value::as_u64),
            tokens_cached: raw
                .pointer("/total/cachedInputTokens")
                .and_then(Value::as_u64),
            tokens_total: raw
                .pointer("/total/totalTokens")
                .and_then(Value::as_u64)
                .or(usage.total_tokens),
        };
    }
    if raw.get("input_tokens").is_some() || raw.get("output_tokens").is_some() {
        let in_key = raw.get("input_tokens").and_then(Value::as_u64);
        let cache_read = raw.get("cache_read_input_tokens").and_then(Value::as_u64);
        let cache_creation = raw
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64);
        let tokens_cached = match (cache_read, cache_creation) {
            (None, None) => None,
            _ => Some(
                cache_read
                    .unwrap_or(0)
                    .saturating_add(cache_creation.unwrap_or(0)),
            ),
        };
        let tokens_in = if in_key.is_some() || tokens_cached.is_some() {
            Some(
                in_key
                    .unwrap_or(0)
                    .saturating_add(tokens_cached.unwrap_or(0)),
            )
        } else {
            None
        };
        let tokens_out = raw.get("output_tokens").and_then(Value::as_u64);
        let tokens_total = usage.total_tokens.or_else(|| {
            Some(
                tokens_in
                    .unwrap_or(0)
                    .saturating_add(tokens_out.unwrap_or(0)),
            )
        });
        return CumulativeTokens {
            tokens_in,
            tokens_out,
            tokens_cached,
            tokens_total,
        };
    }
    if raw.get("inputTokens").is_some() || raw.get("outputTokens").is_some() {
        let tokens_in = raw.get("inputTokens").and_then(Value::as_u64);
        let tokens_out = raw.get("outputTokens").and_then(Value::as_u64);
        let cache_read = raw.get("cacheReadTokens").and_then(Value::as_u64);
        let cache_write = raw.get("cacheWriteTokens").and_then(Value::as_u64);
        let tokens_cached = match (cache_read, cache_write) {
            (None, None) => None,
            _ => Some(
                cache_read
                    .unwrap_or(0)
                    .saturating_add(cache_write.unwrap_or(0)),
            ),
        };
        let tokens_total = usage.total_tokens.or_else(|| {
            Some(
                tokens_in
                    .unwrap_or(0)
                    .saturating_add(tokens_out.unwrap_or(0)),
            )
        });
        return CumulativeTokens {
            tokens_in,
            tokens_out,
            tokens_cached,
            tokens_total,
        };
    }
    CumulativeTokens {
        tokens_in: None,
        tokens_out: None,
        tokens_cached: None,
        tokens_total: usage.total_tokens,
    }
}

#[derive(Default)]
struct ThreadTokenAcc {
    sum: CumulativeTokens,
    codex_by_session: BTreeMap<String, CumulativeTokens>,
    codex_sessionless_latest: Option<CumulativeTokens>,
}

impl ThreadTokenAcc {
    fn push(&mut self, engine: &str, engine_session: Option<String>, usage: &ThreadUsage) {
        if engine == "codex" {
            if let Some(session) = engine_session
                && usage.raw.pointer("/total").is_some()
            {
                self.codex_by_session
                    .insert(session, extract_run_tokens(engine, usage));
                return;
            }
            if usage.raw.pointer("/last").is_some() {
                let last_in = usage
                    .raw
                    .pointer("/last/inputTokens")
                    .and_then(Value::as_u64);
                let last_out = usage
                    .raw
                    .pointer("/last/outputTokens")
                    .and_then(Value::as_u64);
                let last_cached = usage
                    .raw
                    .pointer("/last/cachedInputTokens")
                    .and_then(Value::as_u64);
                let last_total = usage
                    .raw
                    .pointer("/last/totalTokens")
                    .and_then(Value::as_u64)
                    .or_else(|| match (last_in, last_out) {
                        (Some(i), Some(o)) => Some(i.saturating_add(o)),
                        _ => None,
                    })
                    .or(usage.total_tokens);
                add_tokens(
                    &mut self.sum,
                    CumulativeTokens {
                        tokens_in: last_in,
                        tokens_out: last_out,
                        tokens_cached: last_cached,
                        tokens_total: last_total,
                    },
                );
                return;
            }
            if usage.raw.pointer("/total").is_some() {
                self.codex_sessionless_latest = Some(extract_run_tokens(engine, usage));
                return;
            }
        }
        add_tokens(&mut self.sum, extract_run_tokens(engine, usage));
    }

    fn finish(mut self) -> CumulativeTokens {
        for tokens in self.codex_by_session.into_values() {
            add_tokens(&mut self.sum, tokens);
        }
        if let Some(tokens) = self.codex_sessionless_latest {
            add_tokens(&mut self.sum, tokens);
        }
        self.sum
    }
}

/// Aggregated token usage from stored run usage records, grouped by engine, day, model, and tier.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunUsageTotal {
    pub engine: String,
    pub day: String,
    pub model: String,
    pub tier: String,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

#[derive(Clone, Debug)]
struct RunUsageRow {
    engine: String,
    day: String,
    model: String,
    tier: String,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
}

fn resolve_usage_engine(raw_engine: &str, instance_drivers: &BTreeMap<String, String>) -> String {
    if raw_engine == "_local_acp" {
        "acp".to_owned()
    } else if let Some(driver) = instance_drivers.get(raw_engine) {
        driver.clone()
    } else {
        raw_engine.to_owned()
    }
}

fn normalize_tier(raw: &Value, sub: Option<&Value>) -> String {
    let speed = raw
        .get("speed")
        .and_then(Value::as_str)
        .or_else(|| sub.and_then(|obj| obj.get("speed")).and_then(Value::as_str));
    if speed.map(str::trim) == Some("fast") {
        return "fast".to_owned();
    }
    let name = raw
        .get("service_tier")
        .or_else(|| raw.get("serviceTier"))
        .and_then(Value::as_str)
        .or_else(|| {
            sub.and_then(|obj| obj.get("service_tier").or_else(|| obj.get("serviceTier")))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|value| !value.is_empty());
    match name {
        None | Some("default" | "auto") => "standard".to_owned(),
        Some(tier @ ("standard" | "fast" | "priority" | "batch" | "flex")) => tier.to_owned(),
        Some(_) => "other".to_owned(),
    }
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn extract_usage_model(raw: &Value, thread_model: Option<&str>) -> String {
    non_empty_str(raw.get("model"))
        .or_else(|| non_empty_str(raw.get("modelId")))
        .or_else(|| non_empty_str(raw.get("model_id")))
        .or_else(|| non_empty_str(raw.pointer("/model/id")))
        .or_else(|| non_empty_str(raw.get("model/id")))
        .or_else(|| thread_model.map(str::trim).filter(|text| !text.is_empty()))
        .unwrap_or("unknown")
        .to_owned()
}

fn extract_usage_counters(
    raw: &Value,
    total_tokens: Option<u64>,
    codex_obj: Option<&Value>,
) -> (u64, u64, u64, u64) {
    let (mut input, output, cache_read, cache_write) = if let Some(obj) = codex_obj {
        let raw_in = obj.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
        let cached = obj
            .get("cachedInputTokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let output = obj.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
        let cache_write = obj
            .get("cacheWriteTokens")
            .or_else(|| obj.get("cache_write_input_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        (raw_in.saturating_sub(cached), output, cached, cache_write)
    } else if raw.get("input_tokens").is_some()
        || raw.get("output_tokens").is_some()
        || raw.get("cache_read_input_tokens").is_some()
        || raw.get("cache_creation_input_tokens").is_some()
    {
        (
            raw.get("input_tokens").and_then(Value::as_u64).unwrap_or(0),
            raw.get("output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            raw.get("cache_read_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            raw.get("cache_creation_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        )
    } else if raw.get("inputTokens").is_some()
        || raw.get("outputTokens").is_some()
        || raw.get("cacheReadTokens").is_some()
        || raw.get("cachedInputTokens").is_some()
        || raw.get("cacheWriteTokens").is_some()
    {
        (
            raw.get("inputTokens").and_then(Value::as_u64).unwrap_or(0),
            raw.get("outputTokens").and_then(Value::as_u64).unwrap_or(0),
            raw.get("cacheReadTokens")
                .or_else(|| raw.get("cachedInputTokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            raw.get("cacheWriteTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        )
    } else {
        (0, 0, 0, 0)
    };

    if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 {
        let fallback = raw
            .get("used")
            .and_then(Value::as_u64)
            .filter(|&count| count > 0)
            .or_else(|| total_tokens.filter(|&count| count > 0));
        if let Some(total) = fallback {
            input = total;
        }
    }

    (input, output, cache_read, cache_write)
}

impl Store {
    /// Aggregates per-run token usage across stored runs, deduplicating Codex cumulative
    /// snapshots per `(thread_id, engine_session)` and mapping provider instances back to their
    /// base driver.
    pub fn run_usage_totals(&self, since: Option<&str>) -> Result<Vec<RunUsageTotal>> {
        let conn = self.reader();
        let instance_drivers: BTreeMap<String, String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'pref:provider_instances'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|text| {
                serde_json::from_str::<Vec<orbyn_contracts::ProviderInstance>>(&text).ok()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|inst| {
                let driver = if inst.driver == "_local_acp" {
                    "acp".to_owned()
                } else {
                    inst.driver
                };
                (inst.id, driver)
            })
            .collect();

        let mut statement = conn.prepare(
            "SELECT r.thread_id, r.engine, r.engine_session, COALESCE(r.ended_at, r.started_at) AS at,
                    r.usage, t.model
             FROM runs r
             LEFT JOIN threads t ON t.id = r.thread_id
             WHERE r.usage IS NOT NULL
             ORDER BY r.rowid ASC",
        )?;
        let raw_rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;

        let mut direct_rows: Vec<RunUsageRow> = Vec::new();
        let mut codex_by_session: BTreeMap<(String, String), RunUsageRow> = BTreeMap::new();
        let mut codex_sessionless_latest: BTreeMap<String, RunUsageRow> = BTreeMap::new();

        for row in raw_rows {
            let (thread_id, raw_engine, engine_session, at, usage_text, thread_model) = row?;
            let Ok(usage) = serde_json::from_str::<ThreadUsage>(&usage_text) else {
                continue;
            };
            let engine = resolve_usage_engine(&raw_engine, &instance_drivers);
            let day = at.get(..10).unwrap_or("unknown").to_owned();
            let model = extract_usage_model(&usage.raw, thread_model.as_deref());

            let codex_total = if engine == "codex" {
                usage.raw.pointer("/total")
            } else {
                None
            };
            let codex_last = if engine == "codex" {
                usage.raw.pointer("/last")
            } else {
                None
            };

            let (codex_obj, dedup_mode) = if engine == "codex" {
                if engine_session.is_some() && codex_total.is_some() {
                    (codex_total, Some(true))
                } else if codex_last.is_some() {
                    (codex_last, None)
                } else if codex_total.is_some() {
                    (codex_total, Some(false))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };

            let tier = normalize_tier(&usage.raw, codex_obj);
            let (input, output, cache_read, cache_write) =
                extract_usage_counters(&usage.raw, usage.total_tokens, codex_obj);
            if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 {
                continue;
            }

            let parsed = RunUsageRow {
                engine,
                day,
                model,
                tier,
                input,
                output,
                cache_read,
                cache_write,
            };
            match dedup_mode {
                Some(true) => {
                    if let Some(session) = engine_session {
                        codex_by_session.insert((thread_id, session), parsed);
                    }
                }
                Some(false) => {
                    codex_sessionless_latest.insert(thread_id, parsed);
                }
                None => {
                    direct_rows.push(parsed);
                }
            }
        }

        type RunUsageKey = (String, String, String, String);
        type TokenTuple = (u64, u64, u64, u64);
        let mut aggregated: BTreeMap<RunUsageKey, TokenTuple> = BTreeMap::new();
        for row in direct_rows
            .into_iter()
            .chain(codex_by_session.into_values())
            .chain(codex_sessionless_latest.into_values())
        {
            if since.is_some_and(|start| row.day.as_str() < start) {
                continue;
            }
            let entry = aggregated
                .entry((row.engine, row.day, row.model, row.tier))
                .or_insert((0, 0, 0, 0));
            entry.0 = entry.0.saturating_add(row.input);
            entry.1 = entry.1.saturating_add(row.output);
            entry.2 = entry.2.saturating_add(row.cache_read);
            entry.3 = entry.3.saturating_add(row.cache_write);
        }

        Ok(aggregated
            .into_iter()
            .map(
                |((engine, day, model, tier), (input, output, cache_read, cache_write))| {
                    RunUsageTotal {
                        engine,
                        day,
                        model,
                        tier,
                        input,
                        output,
                        cache_read,
                        cache_write,
                    }
                },
            )
            .collect())
    }

    /// Inserts a completed run with `usage` at a caller-supplied timestamp for tests.
    #[cfg(test)]
    pub(crate) fn insert_completed_run_usage(
        &self,
        thread_id: &str,
        engine: &str,
        engine_session: Option<&str>,
        ended_at: &str,
        usage: &ThreadUsage,
    ) {
        let id = new_id();
        let usage_json = serde_json::to_string(usage).unwrap();
        self.writer()
            .execute(
                "INSERT INTO runs (id, thread_id, engine, engine_session, state, owner_epoch, started_at, ended_at, usage)
                 VALUES (?1, ?2, ?3, ?4, 'completed', ?5, ?6, ?6, ?7)",
                params![id, thread_id, engine, engine_session, self.epoch, ended_at, usage_json],
            )
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{ProviderInstance, ThreadUsage};
    use serde_json::json;

    use super::*;
    use crate::store::NewThread;
    use crate::testing::TempDir;

    #[test]
    fn writer_recovery_is_fenced_and_replays_the_failed_runs_own_input() {
        let (_dir, store, project) = open();
        let thread = thread(&store, &project, "codex", None);
        let first = store
            .admit_run(Admission {
                thread_id: &thread,
                prompt: "first",
                actor: "tester",
            })
            .unwrap();
        store
            .set_engine_session(&first.id, "fixture-session")
            .unwrap();
        store
            .finish_run(&first.id, RunState::Completed, None)
            .unwrap();
        let failed = store
            .admit_run(Admission {
                thread_id: &thread,
                prompt: "crew results",
                actor: "crew",
            })
            .unwrap();
        store
            .writer()
            .execute("UPDATE runs SET crew_note = 1 WHERE id = ?1", [&failed.id])
            .unwrap();
        store
            .append_run_event(
                &failed.id,
                &AgUiEvent::Custom {
                    name: "user.attachments".into(),
                    value: json!({"attachments": [{"id": "fixture-attachment"}]}),
                },
            )
            .unwrap();
        store
            .finish_run(
                &failed.id,
                RunState::Failed,
                Some("thread fixture-session already has an active writer"),
            )
            .unwrap();
        let input = store
            .writer_recovery_input(&thread, &failed.id, "codex")
            .unwrap();
        assert_eq!(input.prompt, "crew results");
        assert_eq!(input.attachments, ["fixture-attachment"]);
        let prior = store
            .handoff_excluding_runs(&thread, input.latest_seq, &input.exclude_runs)
            .unwrap();
        assert!(prior.contains("first"));
        assert!(!prior.contains("crew results"));
        let retried = store
            .admit_writer_recovery(&thread, &failed.id, &input, "tester")
            .unwrap();
        assert!(store.run_is_crew_note(&retried.id).unwrap());
        assert!(matches!(
            store.admit_writer_recovery(&thread, &failed.id, &input, "tester"),
            Err(CoreError::StaleOwner)
        ));
        store
            .finish_run(
                &retried.id,
                RunState::Failed,
                Some("Codex session busy: wait"),
            )
            .unwrap();
        store
            .append_thread_event(
                &thread,
                &AgUiEvent::TextMessageStart {
                    message_id: "crew-result".into(),
                    role: "assistant".into(),
                },
            )
            .unwrap();
        store
            .append_thread_event(
                &thread,
                &AgUiEvent::TextMessageContent {
                    message_id: "crew-result".into(),
                    delta: "builder completed".into(),
                },
            )
            .unwrap();
        let input = store
            .writer_recovery_input(&thread, &retried.id, "codex")
            .unwrap();
        assert_eq!(input.exclude_runs, vec![retried.id, failed.id]);
        let handoff = store
            .handoff_excluding_runs(&thread, input.latest_seq, &input.exclude_runs)
            .unwrap();
        assert!(handoff.contains("first"));
        assert!(handoff.contains("builder completed"));
        assert!(!handoff.contains("crew results"));
    }

    #[test]
    fn writer_recovery_rejects_non_writer_errors_and_started_turns() {
        let (_dir, store, project) = open();
        let thread = thread(&store, &project, "codex", None);
        for (error, started) in [
            ("different failure", false),
            ("thread another-session already has an active writer", false),
            ("Codex session busy: test", true),
        ] {
            let run = store
                .admit_run(Admission {
                    thread_id: &thread,
                    prompt: "test",
                    actor: "tester",
                })
                .unwrap();
            store
                .set_engine_session(&run.id, "fixture-session")
                .unwrap();
            if started {
                store.set_engine_turn(&run.id, "turn-1").unwrap();
            }
            store
                .finish_run(&run.id, RunState::Failed, Some(error))
                .unwrap();
            assert!(
                store
                    .writer_recovery_input(&thread, &run.id, "codex")
                    .is_err()
            );
        }
    }

    fn open() -> (TempDir, Store, String) {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
        let project = store
            .add_project(crate::store::NewProject {
                path: "/repo",
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "tester").unwrap();
        (dir, store, project.id)
    }

    fn thread(store: &Store, project_id: &str, engine: &str, model: Option<&str>) -> String {
        store
            .create_thread(NewThread {
                project_id: project_id.to_owned(),
                title: engine.to_owned(),
                engine: engine.to_owned(),
                model: model.map(str::to_owned),
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
            .id
    }

    fn record_running_at(store: &Store, thread_id: &str, started_at: &str, usage: &ThreadUsage) {
        let run = store
            .admit_run(Admission {
                thread_id,
                prompt: "hi",
                actor: "tester",
            })
            .unwrap();
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        store.record_usage(&run.id, usage).unwrap();
        store
            .writer()
            .execute(
                "UPDATE runs SET started_at = ?2 WHERE id = ?1",
                params![run.id, started_at],
            )
            .unwrap();
    }

    fn insert_run_at(
        store: &Store,
        thread_id: &str,
        engine: &str,
        engine_session: Option<&str>,
        ended_at: &str,
        usage: &ThreadUsage,
    ) {
        let id = new_id();
        let usage_json = serde_json::to_string(usage).unwrap();
        store
            .writer()
            .execute(
                "INSERT INTO runs (id, thread_id, engine, engine_session, state, owner_epoch, started_at, ended_at, usage)
                 VALUES (?1, ?2, ?3, ?4, 'completed', 'epoch-a', ?5, ?5, ?6)",
                params![id, thread_id, engine, engine_session, ended_at, usage_json],
            )
            .unwrap();
    }

    #[test]
    fn run_usage_totals_handles_codex_dedup_claude_camel_acp_instances_and_since() {
        let (_dir, store, project_id) = open();

        // Configure provider instances:
        // - `codex-work` -> `codex`
        // - `claude-fast` -> `claude`
        // - `local-acp-inst` -> `_local_acp` (mapped to `acp`)
        let instances = vec![
            ProviderInstance {
                id: "codex-work".into(),
                driver: "codex".into(),
                name: Some("Codex Work".into()),
                accent: None,
                enabled: true,
                program: None,
                args: vec![],
                auto_compact_window: None,
            },
            ProviderInstance {
                id: "claude-fast".into(),
                driver: "claude".into(),
                name: Some("Claude Fast".into()),
                accent: None,
                enabled: true,
                program: None,
                args: vec![],
                auto_compact_window: None,
            },
            ProviderInstance {
                id: "local-acp-inst".into(),
                driver: "_local_acp".into(),
                name: Some("Local ACP".into()),
                accent: None,
                enabled: true,
                program: Some("my-acp".into()),
                args: vec![],
                auto_compact_window: None,
            },
        ];
        store
            .set_setting(
                "pref:provider_instances",
                &serde_json::to_string(&instances).unwrap(),
            )
            .unwrap();

        // 1. Codex cumulative session dedup + cachedInputTokens separation + `/last` fallback.
        let codex_t = thread(&store, &project_id, "codex", Some("gpt-5"));
        // Turn 1 in sess-1 (cumulative 120): should be superseded by Turn 2.
        insert_run_at(
            &store,
            &codex_t,
            "codex",
            Some("sess-1"),
            "2026-12-03T10:00:00Z",
            &ThreadUsage {
                total_tokens: Some(120),
                context_window: None,
                raw: json!({
                    "total": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 },
                    "last": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 }
                }),
            },
        );
        // Turn 2 in sess-1 (cumulative 300): input=250-80=170, cache_read=80, output=50.
        insert_run_at(
            &store,
            &codex_t,
            "codex",
            Some("sess-1"),
            "2026-12-04T10:00:00Z",
            &ThreadUsage {
                total_tokens: Some(300),
                context_window: None,
                raw: json!({
                    "total": { "inputTokens": 250, "cachedInputTokens": 80, "outputTokens": 50, "totalTokens": 300 },
                    "last": { "inputTokens": 150, "cachedInputTokens": 40, "outputTokens": 30, "totalTokens": 180 }
                }),
            },
        );
        // Sessionless `/last` turns sum directly.
        insert_run_at(
            &store,
            &codex_t,
            "codex",
            None,
            "2026-12-04T11:00:00Z",
            &ThreadUsage {
                total_tokens: Some(30),
                context_window: None,
                raw: json!({
                    "total": { "inputTokens": 999, "outputTokens": 999 },
                    "last": { "inputTokens": 20, "cachedInputTokens": 5, "outputTokens": 10 }
                }),
            },
        );
        // Codex provider instance maps to `codex` and also deduplicates by session.
        let codex_inst_t = thread(&store, &project_id, "codex-work", Some("gpt-5"));
        insert_run_at(
            &store,
            &codex_inst_t,
            "codex-work",
            Some("sess-inst"),
            "2026-12-04T12:00:00Z",
            &ThreadUsage {
                total_tokens: Some(60),
                context_window: None,
                raw: json!({
                    "total": { "inputTokens": 50, "cachedInputTokens": 10, "outputTokens": 10 }
                }),
            },
        );

        // 2. Claude snake_case + fast tier + provider instance mapping.
        let claude_t = thread(&store, &project_id, "claude-fast", Some("claude-sonnet-4"));
        insert_run_at(
            &store,
            &claude_t,
            "claude-fast",
            None,
            "2026-12-04T09:00:00Z",
            &ThreadUsage {
                total_tokens: Some(180),
                context_window: None,
                raw: json!({
                    "input_tokens": 100,
                    "output_tokens": 30,
                    "cache_read_input_tokens": 40,
                    "cache_creation_input_tokens": 10,
                    "speed": "fast",
                    "service_tier": "standard"
                }),
            },
        );
        // Older Claude run (for `since` filtering test) with `"default"` tier -> `"standard"`.
        insert_run_at(
            &store,
            &claude_t,
            "claude",
            None,
            "2026-12-01T08:00:00Z",
            &ThreadUsage {
                total_tokens: Some(70),
                context_window: None,
                raw: json!({
                    "input_tokens": 50,
                    "output_tokens": 20,
                    "service_tier": "default",
                    "model": "claude-opus-4"
                }),
            },
        );

        // 3. camelCase engines (kiro, fx, pi, antigravity, grok).
        for (engine, model_key, tier_val) in [
            ("kiro", "modelId", "priority"),
            ("fx", "model_id", "auto"),
            ("pi", "model", "batch"),
            ("antigravity", "modelId", "flex"),
            ("grok", "model", "turbo"),
        ] {
            let t = thread(&store, &project_id, engine, None);
            let mut raw = json!({
                "inputTokens": 10,
                "outputTokens": 5,
                "cacheReadTokens": 3,
                "cacheWriteTokens": 2,
                "serviceTier": tier_val
            });
            raw[model_key] = json!(format!("{engine}-m1"));
            insert_run_at(
                &store,
                &t,
                engine,
                None,
                "2026-12-04T15:00:00Z",
                &ThreadUsage {
                    total_tokens: Some(20),
                    context_window: None,
                    raw,
                },
            );
        }

        // 4. ACP fallback (`used` or `usage.total_tokens` -> `input` only when all 4 counters == 0)
        //    plus `_local_acp` -> `"acp"`, `local-acp-inst` -> `"acp"`, and custom ACP ID preservation.
        let local_acp_t = thread(&store, &project_id, "_local_acp", Some("acp-m1"));
        insert_run_at(
            &store,
            &local_acp_t,
            "_local_acp",
            None,
            "2026-12-04T16:00:00Z",
            &ThreadUsage {
                total_tokens: None,
                context_window: None,
                raw: json!({ "used": 250 }),
            },
        );
        let inst_acp_t = thread(&store, &project_id, "local-acp-inst", None);
        insert_run_at(
            &store,
            &inst_acp_t,
            "local-acp-inst",
            None,
            "2026-12-04T16:30:00Z",
            &ThreadUsage {
                total_tokens: Some(150),
                context_window: None,
                raw: json!({ "model": { "id": "acp-m1" } }),
            },
        );
        let custom_acp_t = thread(&store, &project_id, "kimi", None);
        insert_run_at(
            &store,
            &custom_acp_t,
            "kimi",
            None,
            "2026-12-04T17:00:00Z",
            &ThreadUsage {
                total_tokens: Some(90),
                context_window: None,
                raw: json!({ "tokens": 90 }),
            },
        );
        // Zero-token run should be skipped completely.
        insert_run_at(
            &store,
            &custom_acp_t,
            "kimi",
            None,
            "2026-12-04T17:30:00Z",
            &ThreadUsage {
                total_tokens: Some(0),
                context_window: None,
                raw: json!({}),
            },
        );
        // Running run without ended_at uses started_at.
        let running_t = thread(&store, &project_id, "pi", Some("pi-live"));
        record_running_at(
            &store,
            &running_t,
            "2026-12-04T18:00:00Z",
            &ThreadUsage {
                total_tokens: Some(12),
                context_window: None,
                raw: json!({ "inputTokens": 8, "outputTokens": 4 }),
            },
        );
        // ACP `used` / `total_tokens` fallback must NOT trigger when any of the 4 counters > 0.
        let non_fallback_t = thread(&store, &project_id, "pi", Some("pi-counted"));
        insert_run_at(
            &store,
            &non_fallback_t,
            "pi",
            None,
            "2026-12-04T18:30:00Z",
            &ThreadUsage {
                total_tokens: Some(999),
                context_window: None,
                raw: json!({ "inputTokens": 12, "used": 999 }),
            },
        );

        let expected_since_dec04 = vec![
            RunUsageTotal {
                engine: "acp".into(),
                day: "2026-12-04".into(),
                model: "acp-m1".into(),
                tier: "standard".into(),
                input: 400,
                output: 0,
                cache_read: 0,
                cache_write: 0,
            },
            RunUsageTotal {
                engine: "antigravity".into(),
                day: "2026-12-04".into(),
                model: "antigravity-m1".into(),
                tier: "flex".into(),
                input: 10,
                output: 5,
                cache_read: 3,
                cache_write: 2,
            },
            RunUsageTotal {
                engine: "claude".into(),
                day: "2026-12-04".into(),
                model: "claude-sonnet-4".into(),
                tier: "fast".into(),
                input: 100,
                output: 30,
                cache_read: 40,
                cache_write: 10,
            },
            RunUsageTotal {
                engine: "codex".into(),
                day: "2026-12-04".into(),
                model: "gpt-5".into(),
                tier: "standard".into(),
                // sess-1: (250-80, 50, 80, 0) + last: (20-5, 10, 5, 0) + sess-inst: (50-10, 10, 10, 0)
                input: 170 + 15 + 40,
                output: 50 + 10 + 10,
                cache_read: 80 + 5 + 10,
                cache_write: 0,
            },
            RunUsageTotal {
                engine: "fx".into(),
                day: "2026-12-04".into(),
                model: "fx-m1".into(),
                tier: "standard".into(),
                input: 10,
                output: 5,
                cache_read: 3,
                cache_write: 2,
            },
            RunUsageTotal {
                engine: "grok".into(),
                day: "2026-12-04".into(),
                model: "grok-m1".into(),
                tier: "other".into(),
                input: 10,
                output: 5,
                cache_read: 3,
                cache_write: 2,
            },
            RunUsageTotal {
                engine: "kimi".into(),
                day: "2026-12-04".into(),
                model: "unknown".into(),
                tier: "standard".into(),
                input: 90,
                output: 0,
                cache_read: 0,
                cache_write: 0,
            },
            RunUsageTotal {
                engine: "kiro".into(),
                day: "2026-12-04".into(),
                model: "kiro-m1".into(),
                tier: "priority".into(),
                input: 10,
                output: 5,
                cache_read: 3,
                cache_write: 2,
            },
            RunUsageTotal {
                engine: "pi".into(),
                day: "2026-12-04".into(),
                model: "pi-counted".into(),
                tier: "standard".into(),
                input: 12,
                output: 0,
                cache_read: 0,
                cache_write: 0,
            },
            RunUsageTotal {
                engine: "pi".into(),
                day: "2026-12-04".into(),
                model: "pi-live".into(),
                tier: "standard".into(),
                input: 8,
                output: 4,
                cache_read: 0,
                cache_write: 0,
            },
            RunUsageTotal {
                engine: "pi".into(),
                day: "2026-12-04".into(),
                model: "pi-m1".into(),
                tier: "batch".into(),
                input: 10,
                output: 5,
                cache_read: 3,
                cache_write: 2,
            },
        ];

        let mut expected_all = expected_since_dec04.clone();
        expected_all.insert(
            2,
            RunUsageTotal {
                engine: "claude".into(),
                day: "2026-12-01".into(),
                model: "claude-opus-4".into(),
                tier: "standard".into(),
                input: 50,
                output: 20,
                cache_read: 0,
                cache_write: 0,
            },
        );

        assert_eq!(store.run_usage_totals(None).unwrap(), expected_all);
        assert_eq!(
            store.run_usage_totals(Some("2026-12-04")).unwrap(),
            expected_since_dec04
        );
        assert!(
            store
                .run_usage_totals(Some("2026-12-05"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn codex_cumulative_tokens_prefer_raw_total_when_usage_total_holds_last_fill() {
        let (_dir, store, project_id) = open();
        let codex_t = thread(&store, &project_id, "codex", Some("gpt-5"));
        let run = store
            .admit_run(Admission {
                thread_id: &codex_t,
                prompt: "hi",
                actor: "tester",
            })
            .unwrap();
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        store.set_engine_session(&run.id, "sess-codex").unwrap();
        // `usage.total_tokens` holds `/last/totalTokens` (current context fill = 180),
        // while `/total/totalTokens` holds cumulative session total = 950.
        store
            .record_usage(
                &run.id,
                &ThreadUsage {
                    total_tokens: Some(180),
                    context_window: Some(200_000),
                    raw: json!({
                        "total": {
                            "inputTokens": 700,
                            "cachedInputTokens": 200,
                            "outputTokens": 250,
                            "totalTokens": 950
                        },
                        "last": {
                            "inputTokens": 150,
                            "cachedInputTokens": 50,
                            "outputTokens": 30,
                            "totalTokens": 180
                        }
                    }),
                },
            )
            .unwrap();
        store
            .finish_run(&run.id, RunState::Completed, None)
            .unwrap();

        let cumulative = store.thread_cumulative_tokens(&codex_t).unwrap();
        assert_eq!(
            cumulative,
            CumulativeTokens {
                tokens_in: Some(700),
                tokens_out: Some(250),
                tokens_cached: Some(200),
                tokens_total: Some(950),
            }
        );
    }

    #[test]
    fn set_thread_usage_and_record_run_usage_only_separate_context_and_billing() {
        let (_dir, store, project_id) = open();
        let tid = thread(&store, &project_id, "claude", Some("claude-sonnet-4"));
        let r1 = store
            .admit_run(Admission {
                thread_id: &tid,
                prompt: "hello",
                actor: "tester",
            })
            .unwrap();
        store.mark_starting(&r1.id).unwrap();
        store.mark_running(&r1.id).unwrap();
        store
            .record_usage(
                &r1.id,
                &ThreadUsage {
                    total_tokens: Some(1000),
                    context_window: Some(200_000),
                    raw: json!({ "input_tokens": 800, "output_tokens": 200 }),
                },
            )
            .unwrap();
        store.finish_run(&r1.id, RunState::Completed, None).unwrap();

        // Clear thread context usage without losing cumulative billing tokens.
        store.set_thread_usage(&tid, None).unwrap();
        assert_eq!(store.usage(&tid).unwrap(), None);
        assert_eq!(
            store.thread_cumulative_tokens(&tid).unwrap().tokens_total,
            Some(1000)
        );

        // Set post-compaction thread context usage without altering cumulative billing tokens.
        let after = ThreadUsage {
            total_tokens: Some(120),
            context_window: Some(200_000),
            raw: json!({ "compacted": true, "afterTokens": 120 }),
        };
        store.set_thread_usage(&tid, Some(&after)).unwrap();
        assert_eq!(store.usage(&tid).unwrap(), Some(after.clone()));
        assert_eq!(
            store.thread_cumulative_tokens(&tid).unwrap().tokens_total,
            Some(1000)
        );

        // Record run-only billing usage on a second run without touching threads.usage.
        let r2 = store
            .admit_run(Admission {
                thread_id: &tid,
                prompt: "/compact",
                actor: "tester",
            })
            .unwrap();
        store.mark_starting(&r2.id).unwrap();
        store.mark_running(&r2.id).unwrap();
        store
            .record_run_usage_only(
                &r2.id,
                &ThreadUsage {
                    total_tokens: Some(400),
                    context_window: Some(200_000),
                    raw: json!({ "input_tokens": 300, "output_tokens": 100 }),
                },
            )
            .unwrap();
        assert_eq!(store.usage(&tid).unwrap(), Some(after));
        assert_eq!(
            store.thread_cumulative_tokens(&tid).unwrap().tokens_total,
            Some(1400)
        );
    }

    #[test]
    fn has_compactable_history_checks_sessions_and_non_compact_runs() {
        let (_dir, store, project_id) = open();

        // 1. Empty thread has no compactable history.
        let empty = thread(&store, &project_id, "codex", None);
        assert!(!store.has_compactable_history(&empty).unwrap());

        // 2. Thread with only a /compact run has no compactable history.
        let compact_only = thread(&store, &project_id, "codex", None);
        let c_run = store
            .admit_run(Admission {
                thread_id: &compact_only,
                prompt: "/compact",
                actor: "tester",
            })
            .unwrap();
        store.mark_starting(&c_run.id).unwrap();
        store.mark_running(&c_run.id).unwrap();
        store
            .finish_run(&c_run.id, RunState::Completed, None)
            .unwrap();
        assert!(!store.has_compactable_history(&compact_only).unwrap());

        // 3. Thread with a cancelled non-compact run has compactable history.
        let cancelled = thread(&store, &project_id, "codex", None);
        let k_run = store
            .admit_run(Admission {
                thread_id: &cancelled,
                prompt: "explain this",
                actor: "tester",
            })
            .unwrap();
        store
            .finish_run(&k_run.id, RunState::Cancelled, None)
            .unwrap();
        assert!(store.has_compactable_history(&cancelled).unwrap());

        // 4. Thread with engine_session set has compactable history even without runs.
        let resumed = thread(&store, &project_id, "codex", None);
        store
            .writer()
            .execute(
                "UPDATE threads SET engine_session = 'sess-imported' WHERE id = ?1",
                [&resumed],
            )
            .unwrap();
        assert!(store.has_compactable_history(&resumed).unwrap());
    }
}
