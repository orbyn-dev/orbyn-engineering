//! Background crew run starts, claims, recovery, and unwinding.

use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::super::Store;
use super::{
    BackgroundRunRow, Recovered, RunEnd, Unwound, audit, crew_in, discard_lead_in, end_run,
    hold_tasks_and_end_run, run_row, running_in,
};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

impl Store {
    /// Opens a run for an enabled crew, with the crew's budget. A crew that is off, or already running, is refused. The trigger
    /// that calls this is slice 4h.
    pub fn start_background_run(&self, crew: &str) -> Result<BackgroundRunRow> {
        self.start_background_run_as(crew, &new_id(), "crew")
    }

    /// `start_background_run` with the run's id given. A run that has a lead thread of its own takes that thread's id, so the run, the
    /// thread and the Crew tasks of the thread (whose crew id is the thread's id) find each other with no extra column.
    pub fn start_background_run_as(
        &self,
        crew: &str,
        id: &str,
        actor: &str,
    ) -> Result<BackgroundRunRow> {
        let id = id.to_owned();
        self.commit(|tx, _| {
            let current = crew_in(tx, crew)?;
            if !current.enabled {
                return Err(CoreError::PolicyDenied(
                    "this background crew is off".into(),
                ));
            }
            if running_in(tx, crew)?.is_some() {
                return Err(CoreError::RunsActive);
            }
            audit(
                tx,
                actor,
                "crew.background.run.start",
                crew,
                json!({
                    "run": id,
                    "budget_turns": current.budget_turns,
                    "budget_minutes": current.budget_minutes,
                }),
            )?;
            let stamp = now();
            tx.execute(
                "INSERT INTO crew_background_runs (id, background_id, state, budget_turns, budget_minutes, started_at, updated_at)
                 VALUES (?1, ?2, 'running', ?3, ?4, ?5, ?5)",
                params![id, crew, current.budget_turns, current.budget_minutes, stamp],
            )?;
            Ok(tx.query_row(
                "SELECT * FROM crew_background_runs WHERE id = ?1",
                [&id],
                run_row,
            )?)
        })
    }

    /// Adds what a running run spent. Reaching either number of its budget stops it with the reason `budget` and puts it in the review
    /// queue. A spend writes its audit row (and a stop its own) before the run row changes, in the same transaction. A run that is not running is refused.
    pub fn add_background_spend(
        &self,
        run: &str,
        turns: u32,
        minutes: u32,
    ) -> Result<BackgroundRunRow> {
        self.commit(|tx, _| {
            let current = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("background run".into()))?;
            if current.state != "running" {
                return Err(CoreError::RunClosed);
            }
            let turns_spent = current.turns_spent.saturating_add(turns);
            let minutes_spent = current.minutes_spent.saturating_add(minutes);
            // The spend's audit row comes before the run row changes; a stop it causes writes its own audit row before the one update
            // that records both the spend and the stop.
            audit(
                tx,
                "crew",
                "crew.background.run.spend",
                &current.background_id,
                json!({
                    "run": run,
                    "turns": turns,
                    "minutes": minutes,
                    "turns_spent": turns_spent,
                    "minutes_spent": minutes_spent,
                }),
            )?;
            let spent = BackgroundRunRow {
                turns_spent,
                minutes_spent,
                ..current
            };
            if turns_spent >= spent.budget_turns || minutes_spent >= spent.budget_minutes {
                end_run(
                    tx,
                    &spent,
                    RunEnd::Stopped("budget"),
                    Some("The run reached its budget and stopped."),
                    "crew",
                )?;
            } else {
                tx.execute(
                    "UPDATE crew_background_runs SET turns_spent = ?2, minutes_spent = ?3, updated_at = ?4 WHERE id = ?1",
                    params![run, turns_spent, minutes_spent, now()],
                )?;
            }
            Ok(tx.query_row(
                "SELECT * FROM crew_background_runs WHERE id = ?1",
                [run],
                run_row,
            )?)
        })
    }

    /// Whether one exact background event has already been claimed. The issue-label listener uses it to tell its
    /// first sight of a crew (when it must baseline the labels already there) from a later pass, without reading the
    /// whole claim table.
    pub fn background_event_claimed(&self, identity: &str) -> Result<bool> {
        let conn = self.reader();
        let claimed: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM crew_background_events WHERE identity = ?1)",
            [identity],
            |row| row.get(0),
        )?;
        Ok(claimed == 1)
    }

    /// First-write-wins claim of one background event: true when this firing is new, false when the same event has
    /// already fired. The row is never removed, so a repeat of the same event starts nothing new, and a firing that
    /// was refused keeps its row: nothing is retried on a timer (docs/crew/background-engine-start.md, section 2).
    pub fn claim_background_event(&self, identity: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let n = tx.execute(
                "INSERT OR IGNORE INTO crew_background_events (identity, claimed_unix) VALUES (?1, ?2)",
                params![identity, now()],
            )?;
            Ok(n == 1)
        })
    }

    /// The newest schedule window start (in unix seconds) this crew has fired (claimed), or none. A start at or before it
    /// never fires again, so a clock that moves back cannot re-fire a window the crew already had, and a window that was only
    /// claimed counts as fired.
    pub fn latest_schedule_bucket(&self, crew: &str) -> Result<Option<i64>> {
        self.latest_bucket("schedule", crew)
    }

    /// The newest window start claimed for a crew under `prefix` (`schedule` or `watch`).
    pub(in super::super) fn latest_bucket(&self, prefix: &str, crew: &str) -> Result<Option<i64>> {
        let low = format!("{prefix}:{crew}:");
        // ':' is followed by ';' in byte order, so this range is every identity that starts with `low`.
        let high = format!("{prefix}:{crew};");
        let conn = self.reader();
        Ok(conn.query_row(
            "SELECT MAX(CAST(substr(identity, ?3) AS INTEGER)) FROM crew_background_events WHERE identity >= ?1 AND identity < ?2",
            params![low, high, low.chars().count() as i64 + 1],
            |row| row.get::<_, Option<i64>>(0),
        )?)
    }

    /// A listener firing the start refused, as one audit row beside the refusal: which listener fired and a fixed category of the
    /// refusal, never the refusal's text and never any event text. `kind` is the listener's own name (`schedule`, `ci`,
    /// `issue_label` or `dependency_update`), and `reason` is one of the listener's own words.
    pub fn audit_background_listener_refusal(
        &self,
        crew: &str,
        kind: &str,
        reason: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            audit(
                tx,
                "crew",
                "crew.background.listener.refused",
                crew,
                json!({ "listener": kind, "reason": reason }),
            )
        })
    }

    /// One run by id.
    pub fn background_run(&self, id: &str) -> Result<Option<BackgroundRunRow>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM crew_background_runs WHERE id = ?1",
                [id],
                run_row,
            )
            .optional()?)
    }

    /// Settles the background runs a crash left `running`. Call it only from `Core::open`, after the data-directory owner lock is
    /// taken and before any starter or listener exists, so no live starter can still be working. A run whose task has a worker in
    /// `running`, `verifying` or `changed_approach` is left to Crew task recovery, which ends it through the task's own end (with
    /// Crew off at startup such a run stays `running`). Every other running run is ended `needs_review` in one transaction with its
    /// audit: a run with no task; a run whose task is held for a person (`briefed`, `routed`, and worker-less `running` or
    /// `verifying` move to `needs_person`, compare-and-set, no engine; a worker-less `changed_approach`, `failed` or
    /// already waiting task stays as it is); and a run whose task already ended. Nothing is brought back and no engine work starts.
    /// Terminal runs never change and a repeat finds nothing. The held tasks come back with the reason, for the caller to release
    /// their leases and give each a result once a `Core` exists. A failing transaction fails `Core::open`: startup is fail-closed,
    /// as `Store::recover` is.
    pub fn recover_background_starts(&self) -> Result<Recovered> {
        const NO_TASK: &str = "The background run was interrupted before its task was created. Start another run when you are ready.";
        const HELD: &str =
            "The app stopped before this run's worker started. Its task waits for a person.";
        const ENDED: &str = "The run's task ended, but the app stopped before the run was closed.";
        const LEFT: &str =
            "The app stopped before this run was closed. Its task is left as it was.";
        self.commit(|tx, _| {
            let mut held_all = Vec::new();
            let runs = {
                let mut statement = tx.prepare(
                    "SELECT * FROM crew_background_runs b WHERE b.state = 'running'
                     AND NOT EXISTS (SELECT 1 FROM crew_tasks t JOIN crew_runs r ON r.task_id = t.id
                                     WHERE t.crew_id = b.id AND t.state IN ('running', 'verifying', 'changed_approach')
                                     AND r.worker_thread_id IS NOT NULL)",
                )?;
                statement
                    .query_map([], run_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for run in &runs {
                let tasks = {
                    let mut statement = tx.prepare("SELECT * FROM crew_tasks WHERE crew_id = ?1")?;
                    statement
                        .query_map([&run.id], super::super::crew::task_row)?
                        .collect::<rusqlite::Result<Vec<_>>>()?
                };
                let why = if tasks.is_empty() {
                    NO_TASK
                } else if tasks
                    .iter()
                    .any(|task| crate::util::primitives::crew_lifecycle::allowed(&task.state, "needs_person"))
                {
                    HELD
                } else if tasks
                    .iter()
                    .all(|task| crate::util::primitives::crew_lifecycle::is_final(&task.state))
                {
                    ENDED
                } else {
                    LEFT
                };
                audit(
                    tx,
                    "core",
                    "crew.background.run.recover",
                    &run.background_id,
                    json!({
                        "run": run.id,
                        "why": why,
                        "tasks": tasks.iter().map(|task| json!({ "id": task.id, "state": task.state })).collect::<Vec<_>>(),
                    }),
                )?;
                match hold_tasks_and_end_run(tx, run, why, "core")? {
                    Some(held) => held_all.extend(held.into_iter().map(|task| (task, why))),
                    None => end_run(tx, run, RunEnd::NeedsReview(why), Some(why), "core")?,
                }
            }
            Ok(Recovered {
                runs: runs.len(),
                held: held_all,
            })
        })
    }

    /// Whether `thread_id` is the worker of a task whose lead thread is a background run's (a run's id is its lead thread's id).
    pub fn is_background_worker(&self, thread_id: &str) -> Result<bool> {
        Ok(self.reader().query_row(
            "SELECT EXISTS(SELECT 1 FROM crew_runs r JOIN crew_background_runs b ON b.id = r.lead_thread_id
             WHERE r.worker_thread_id = ?1)",
            [thread_id],
            |row| row.get(0),
        )?)
    }

    /// How many turns a task's worker has had: the runs of its worker thread. A task with no worker has had none.
    pub fn crew_worker_turns(&self, task_id: &str) -> Result<u32> {
        Ok(self
            .reader()
            .query_row(
                "SELECT COUNT(*) FROM runs WHERE thread_id = (SELECT worker_thread_id FROM crew_runs WHERE task_id = ?1)",
                [task_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// Settles a refused start in one commit. With no task yet, the run and its lead thread are all taken
    /// back, so a crash leaves nothing half done. Once a task exists the run is retained for review instead: the tasks are held for
    /// a person and the run ends `needs_review` (`hold_tasks_and_end_run`). The refusal audit is in the same commit either way.
    /// Repeating this is harmless: a missing or already ended run changes nothing.
    pub fn unwind_background_run(&self, run: &str, why: &str) -> Result<Unwound> {
        let unwound = self.commit(|tx, _| {
            let Some(current) = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?
            else {
                return Ok(Unwound::default());
            };
            if current.state != "running" {
                return Ok(Unwound::default());
            }
            audit(
                tx,
                "crew",
                "crew.background.run.refused",
                &current.background_id,
                json!({ "run": run, "why": why }),
            )?;
            if let Some(held) = hold_tasks_and_end_run(tx, &current, why, "crew")? {
                return Ok(Unwound {
                    discarded: false,
                    held,
                    deleted_threads: Vec::new(),
                });
            }
            tx.execute("DELETE FROM crew_background_runs WHERE id = ?1", [run])?;
            let deleted_threads = discard_lead_in(tx, run)?;
            Ok(Unwound {
                discarded: true,
                held: Vec::new(),
                deleted_threads,
            })
        })?;
        for id in &unwound.deleted_threads {
            self.hub.remove(id);
        }
        Ok(unwound)
    }

    /// Takes back the lead thread of a start that failed before its run row existed, in one commit. A thread that has a
    /// run or a task is left alone, and so is one that is already gone, so repeating this is harmless.
    pub fn discard_unopened_background_lead(&self, thread_id: &str) -> Result<()> {
        let deleted = self.commit(|tx, _| {
            let used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM crew_background_runs WHERE id = ?1)
                    OR EXISTS(SELECT 1 FROM crew_tasks WHERE crew_id = ?1)",
                [thread_id],
                |row| row.get(0),
            )?;
            let present: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads WHERE id = ?1)",
                [thread_id],
                |row| row.get(0),
            )?;
            if used || !present {
                return Ok(Vec::new());
            }
            discard_lead_in(tx, thread_id)
        })?;
        for id in &deleted {
            self.hub.remove(id);
        }
        Ok(())
    }

    /// Ends a run whose start a guard refused before any task existed, keeping its row as the crew's history: the run
    /// is left `stopped`, with no stop reason, `reason_code` naming the refusal and the one sentence in
    /// `review_reason`, and it waits for nobody (`review_waiting` is false). Nothing ran, so any lead thread of the
    /// run is removed in the same transaction and the person has only the history row to read; the row keeps the
    /// thread's id. Audited as the refusal in the same transaction. A missing or already-ended run changes nothing and
    /// returns `None`.
    pub fn end_background_run_not_started(
        &self,
        run: &str,
        code: &str,
        why: &str,
        actor: &str,
    ) -> Result<Option<BackgroundRunRow>> {
        let (kept, deleted_threads) = self.commit(|tx, _| {
            let Some(current) = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?
            else {
                return Ok((None, Vec::new()));
            };
            if current.state != "running" {
                return Ok((None, Vec::new()));
            }
            audit(
                tx,
                actor,
                "crew.background.run.refused",
                &current.background_id,
                json!({ "run": run, "reason_code": code, "why": why }),
            )?;
            let stamp = now();
            tx.execute(
                "UPDATE crew_background_runs SET state = 'stopped', stop_reason = NULL, reason_code = ?2,
                     review_waiting = 0, review_reason = ?3, updated_at = ?4, ended_at = ?4
                 WHERE id = ?1 AND state = 'running'",
                params![run, code, why, stamp],
            )?;
            let deleted = discard_lead_in(tx, run)?;
            let row = tx
                .query_row(
                    "SELECT * FROM crew_background_runs WHERE id = ?1",
                    [run],
                    run_row,
                )
                .optional()?;
            Ok((row, deleted))
        })?;
        for id in &deleted_threads {
            self.hub.remove(id);
        }
        Ok(kept)
    }

    /// Ends a running run: stopped for a reason, or finished with work for review. Audited in the same transaction.
    pub fn end_background_run(&self, run: &str, end: RunEnd<'_>) -> Result<BackgroundRunRow> {
        self.end_background_run_spent(run, end, None)
    }
}
