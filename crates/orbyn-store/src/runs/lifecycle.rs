//! Run admission, state transitions, event appending, and active-run queries.

use orbyn_contracts::{AgUiEvent, ChiefCommsMode, Run, RunState, ThreadEvent};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use super::RUN_COLUMNS;
use crate::db::events_batch::insert_events_batch;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};
use crate::{
    Appended, AuditRecord, Store, insert_audit, insert_event, parse_wire, run_row, wire_name,
};

pub struct Admission<'a> {
    pub thread_id: &'a str,
    pub prompt: &'a str,
    pub actor: &'a str,
}

/// The owner and state read inside the writing transaction.
pub struct Guard {
    pub thread_id: String,
    pub state: RunState,
}

/// Rejects a write from a non-owner or against a finished run.
pub fn guard_active(tx: &Transaction<'_>, epoch: &str, run_id: &str) -> Result<Guard> {
    let row: Option<(String, String, String)> = tx
        .prepare_cached("SELECT thread_id, state, owner_epoch FROM runs WHERE id = ?1")?
        .query_row([run_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()?;
    let (thread_id, state, owner) = row.ok_or_else(|| CoreError::NotFound("run".into()))?;
    let state: RunState = parse_wire(1, state)?;
    if state.is_terminal() {
        return Err(CoreError::RunClosed);
    }
    if owner != epoch {
        return Err(CoreError::StaleOwner);
    }
    Ok(Guard { thread_id, state })
}

pub fn set_state(tx: &Transaction<'_>, run_id: &str, from: RunState, to: RunState) -> Result<()> {
    let changed = tx
        .prepare_cached("UPDATE runs SET state = ?2 WHERE id = ?1 AND state = ?3")?
        .execute(params![run_id, wire_name(to)?, wire_name(from)?])?;
    if changed == 0 {
        return Err(CoreError::InvalidTransition {
            from: wire_name(from)?,
            to: wire_name(to)?,
        });
    }
    Ok(())
}

impl Store {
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

    /// Returns the run promoted from `queued_message_id`, if any (indexed by
    /// `runs_by_queued_message`).
    pub fn run_for_queued_message(&self, queued_message_id: &str) -> Result<Option<Run>> {
        self.reader()
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM runs WHERE queued_message_id = ?1 \
                     ORDER BY rowid DESC LIMIT 1"
                ),
                [queued_message_id],
                run_row,
            )
            .optional()
            .map_err(Into::into)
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
        self.mark_running_with_plan(run_id, None, false)
    }

    pub fn mark_running_with_plan(
        &self,
        run_id: &str,
        plan: Option<&crate::SoloPlanStamp>,
        retry: bool,
    ) -> Result<()> {
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            match guard.state {
                RunState::Starting => set_state(tx, run_id, RunState::Starting, RunState::Running),
                RunState::Running | RunState::AwaitingApproval => Ok(()),
                other => Err(CoreError::InvalidTransition {
                    from: wire_name(other)?,
                    to: wire_name(RunState::Running)?,
                }),
            }?;
            // The driver returned a start handle for this exact input. A plan
            // edited during startup must never be substituted for that input.
            if let Some(event) = plan.and_then(|p| p.event("session_plan.included", retry)) {
                insert_event(tx, appended, &guard.thread_id, Some(run_id), &event)?;
            }
            crate::crew_plan_steps::record_started(tx, &guard.thread_id, run_id)
        })
    }

    /// Appends an engine event for a live run owned by this process.
    pub fn append_run_event(&self, run_id: &str, event: &AgUiEvent) -> Result<ThreadEvent> {
        self.append_run_events(run_id, std::slice::from_ref(event))?
            .pop()
            .ok_or_else(|| CoreError::Internal("missing appended event".into()))
    }

    /// Atomically verifies the run is active and appends `events` in a single transaction;
    /// an empty slice returns `Ok(Vec::new())` without running `guard_active`.
    pub fn append_run_events(
        &self,
        run_id: &str,
        events: &[AgUiEvent],
    ) -> Result<Vec<ThreadEvent>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            insert_events_batch(tx, appended, &guard.thread_id, Some(run_id), events)
        })
    }

    /// Atomically verifies the run is active and owned by this process, writes one audit row
    /// before the effect (rule 6), and appends every event in `events` inside one `Immediate`
    /// transaction. Subscribers wake via `EventHub::committed` strictly post-commit.
    pub fn append_run_events_with_audit(
        &self,
        run_id: &str,
        audit: &AuditRecord,
        events: &[AgUiEvent],
    ) -> Result<Vec<ThreadEvent>> {
        if events.is_empty() {
            return Err(CoreError::Invalid("at least one event is required".into()));
        }
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            insert_audit(tx, audit)?;
            insert_events_batch(tx, appended, &guard.thread_id, Some(run_id), events)
        })
    }

    /// Persists the Chief communication mode for an active run once. If a mode is already
    /// stored (for example on session-loss retry), keeps and returns the existing mode so
    /// per-run visibility stays immutable.
    pub fn set_run_chief_comms_mode(
        &self,
        run_id: &str,
        mode: ChiefCommsMode,
    ) -> Result<ChiefCommsMode> {
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            let existing: Option<String> = tx
                .query_row(
                    "SELECT chief_comms_mode FROM runs WHERE id = ?1",
                    [run_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            if let Some(raw) = existing {
                return Ok(parse_wire(0, raw)?);
            }
            tx.execute(
                "UPDATE runs SET chief_comms_mode = ?2 WHERE id = ?1",
                params![run_id, wire_name(mode)?],
            )?;
            Ok(mode)
        })
    }

    /// Reads the persisted Chief communication mode for `run_id`, if one was recorded.
    pub fn run_chief_comms_mode(&self, run_id: &str) -> Result<Option<ChiefCommsMode>> {
        let raw: Option<String> = self
            .reader()
            .query_row(
                "SELECT chief_comms_mode FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        raw.map(|text| parse_wire(0, text))
            .transpose()
            .map_err(Into::into)
    }

    /// Marks an active run as ending in a silent Chief handoff with active delegated work.
    pub fn mark_run_silent_handoff(&self, run_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE runs SET chief_silent_handoff = 1 WHERE id = ?1",
                [run_id],
            )?;
            Ok(())
        })
    }

    /// True when `run_id` was marked as a silent Chief handoff.
    pub fn run_is_silent_handoff(&self, run_id: &str) -> Result<bool> {
        Ok(self
            .reader()
            .query_row(
                "SELECT chief_silent_handoff != 0 FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Appends an event that belongs to the thread rather than to one run, such as a
    /// steer's mark after its message moved to the queue.
    pub fn append_thread_event(&self, thread_id: &str, event: &AgUiEvent) -> Result<ThreadEvent> {
        self.commit(|tx, appended| insert_event(tx, appended, thread_id, None, event))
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

    /// Competes with request_stop_if_original_prompt in the same writer transaction.
    /// Record the start before delivery, even when the client reuses a message ID.
    pub fn start_user_steer(&self, run_id: &str, message_id: &str) -> Result<()> {
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            let stopped: bool = tx.query_row(
                "SELECT stop_requested FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )?;
            if stopped {
                return Err(CoreError::RunClosed);
            }
            insert_event(
                tx,
                appended,
                &guard.thread_id,
                Some(run_id),
                &AgUiEvent::TextMessageStart {
                    message_id: message_id.to_owned(),
                    role: "user".into(),
                },
            )?;
            Ok(())
        })
    }

    /// Stop by instruction only while the original admission remains the sole
    /// user request. Count starts in the event log, not the bounded, filtered
    /// message history, so even an in-flight steer disqualifies the target.
    pub fn request_stop_if_original_prompt(
        &self,
        thread_id: &str,
        run_id: &str,
        prompt: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            if guard.thread_id != thread_id {
                return Ok(false);
            }
            let changed = tx.execute(
                "UPDATE runs SET stop_requested = 1
                 WHERE id = ?1 AND thread_id = ?2 AND stop_requested = 0
                   AND NOT EXISTS (SELECT 1 FROM queued_messages WHERE thread_id = ?2)
                   AND EXISTS (SELECT 1 FROM thread_messages WHERE run_key = ?1
                       AND thread_id = ?2 AND role = 'user' AND message_id = ?1 || ':prompt'
                       AND text = ?3)
                   AND 1 = (SELECT COUNT(*) FROM thread_events
                       WHERE thread_id = ?2 AND run_id = ?1
                       AND json_extract(event, '$.type') = 'TEXT_MESSAGE_START'
                       AND json_extract(event, '$.role') = 'user')",
                params![run_id, thread_id, prompt],
            )?;
            Ok(changed == 1)
        })
    }

    pub fn active_runs(&self) -> Result<Vec<Run>> {
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM runs WHERE state IN {}",
            crate::ACTIVE_STATES
        ))?;
        let rows = statement.query_map([], run_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The id and engine of every run that has not ended.
    pub fn active_run_engines(&self) -> Result<Vec<(String, String)>> {
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT id, engine FROM runs WHERE state IN {}",
            crate::ACTIVE_STATES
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
                crate::ACTIVE_STATES
            ),
            [engine],
            |row| row.get(0),
        )?)
    }
}

pub fn admit_in(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    epoch: &str,
    admission: &Admission<'_>,
) -> Result<Run> {
    admit_in_for_engine(tx, appended, epoch, admission, None)
}

/// The preparation retry owns an immutable provider choice; thread preferences
/// remain the owner's current selection.
pub fn admit_in_for_engine(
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
    if actor.starts_with("system:") && crate::setup::failed(tx, thread_id)? {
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
    crate::threads::clear_limit(tx, thread_id)?;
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
        chief_comms_mode: None,
        chief_silent_handoff: false,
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
    crate::setup::capture_input(tx, &run, prompt, &[])?;
    Ok(run)
}

#[cfg(test)]
mod queued_link_tests {
    use orbyn_contracts::ModelSelection;

    use crate::tests::fixture;

    #[test]
    fn conditional_stop_checks_admission_and_fences_later_user_steers() {
        let f = fixture();
        let run = crate::tests::admit(&f.store, &f.thread).unwrap();
        let stop = |thread, prompt| {
            f.store
                .request_stop_if_original_prompt(thread, &run.id, prompt)
                .unwrap()
        };
        assert!(!stop("other", "hi"));
        assert!(!stop(&f.thread, "changed"));
        assert!(stop(&f.thread, "hi"));
        assert!(matches!(
            f.store.start_user_steer(&run.id, "late"),
            Err(crate::error::CoreError::RunClosed)
        ));
        assert_eq!(f.store.run_messages(&run.id, 2).unwrap().len(), 1);
    }

    #[test]
    fn run_for_queued_message_returns_exact_promoted_run() {
        let f = fixture();
        let q1 = f
            .store
            .enqueue(&f.thread, "first queued", &[], &ModelSelection::default())
            .unwrap();
        let q2 = f
            .store
            .enqueue(&f.thread, "second queued", &[], &ModelSelection::default())
            .unwrap();
        assert!(f.store.run_for_queued_message(&q1.id).unwrap().is_none());
        assert!(f.store.run_for_queued_message(&q2.id).unwrap().is_none());

        let (run1, _) = f.store.admit_next(&f.thread, "user").unwrap().unwrap();
        assert_eq!(
            f.store
                .run_for_queued_message(&q1.id)
                .unwrap()
                .map(|r| r.id),
            Some(run1.id)
        );
        assert!(f.store.run_for_queued_message(&q2.id).unwrap().is_none());
    }
}
