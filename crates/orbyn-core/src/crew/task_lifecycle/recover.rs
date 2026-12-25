//! After a restart. A task's verification and its budget timer live in memory, so a task left
//! `running` or `verifying` is picked up when the core starts: a verifying task is verified now,
//! a running builder or fix task whose worker has no run (a queue stranded behind a dead run is cleared) resumes once with the
//! same thread and key. A second (or later) interruption of a builder/fix is not auto-resumed: it is
//! held in `needs_person` so the lead can resume the same attempt explicitly, and unknown writes from
//! an interrupted turn are surfaced first and never auto-resumed. A reviewer or a task the restart may
//! not resume stops with `engine_error`. Every budget timer is set again with what is left of its
//! budget, off time free, and the interrupted progress recorded is only what was durable.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{ResultState, StopReason};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::settle::resume_prompt;
use crate::crew::verify::budget_left_after_downtime;
use crate::store::{CrewRun, CrewTask, Lane, ResumeOutcome, lane};

impl Core {
    /// Starts `recover_crew_tasks` in the background when there is a runtime to run it in. The task holds the core weakly: it
    /// is never joined, so a strong handle would keep the app (its store and its data-folder lock) alive past its owner, and
    /// on Windows that keeps the folder from being removed.
    pub(crate) fn recover_crew_tasks_soon(self: &Arc<Self>) {
        if !self.crew_enabled() {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let core = Arc::downgrade(self);
            runtime.spawn(async move {
                if let Some(core) = core.upgrade() {
                    core.recover_crew_tasks().await;
                }
            });
        }
    }

    pub(crate) async fn recover_crew_tasks(self: &Arc<Self>) {
        let restart_at = crate::util::unix_now();
        let Ok(tasks) = self.store.crew_tasks_in_flight() else {
            return;
        };
        // Recovery can itself put a task on hold. Credit only the holds that predate this pass.
        self.excuse_held_downtime(restart_at);
        for (task, run) in tasks {
            match self.store.crew_correction_for_task(&task.id) {
                Ok(Some(_)) => {
                    // The forge correction owner resumes deterministic work without a worker or provider timer.
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(
                        %error,
                        task = %task.id,
                        "skipping crew task recovery because forge correction lookup failed"
                    );
                    continue;
                }
            }
            // Read before any downtime credit moves the task's newest event: this is what was durable.
            let progress = self.last_progress(&task, &run);
            if let Some(worker) = run.worker_thread_id.as_deref()
                && self.recovery.uncertain_threads.contains(worker)
            {
                if self
                    .store
                    .thread(worker)
                    .is_ok_and(|thread| thread.active_run.is_some())
                {
                    continue;
                }
                self.clear_stranded_queue(&task.id, worker);
                tracing::warn!(
                    task = %task.id,
                    worker = %worker,
                    "stopping crew task after restart: worker had uncertain in-flight tool effects"
                );
                // Unknown writes come before any resume: hold a resumable builder/fix so the person can see
                // it, refuse an unsafe resume, and reconcile; a non-resumable task stops as before.
                if self.can_hold_crash_loop(&task, &run) {
                    self.hold_after_restart(&task, &run, "uncertain_tool_effects", &progress, true);
                } else {
                    self.stop_after_restart(&task.id, "uncertain_tool_effects");
                }
                continue;
            }
            if let Ok(Some(brief)) = self.store.crew_brief(&task.id) {
                // The app being off spends no minutes: count only up to the task's last recorded event.
                let last = self
                    .store
                    .crew_task_last_event(&task.id)
                    .ok()
                    .flatten()
                    .or_else(|| crate::util::parse_time(&task.updated_at))
                    .unwrap_or(restart_at);
                let left = budget_left_after_downtime(
                    &task.created_at,
                    u64::from(brief.budget.minutes),
                    last,
                    run.downtime_secs,
                );
                // Excused only after the allowance above was read from the earlier restarts' downtime.
                let off = restart_at.saturating_sub(last);
                if let Err(error) = self.store.excuse_crew_downtime(&task.id, off) {
                    tracing::warn!(%error, task = %task.id, "could not record a crew task's off time");
                }
                if left.is_zero() {
                    self.crew_budget_ended(&task.id);
                    continue;
                }
                self.watch_crew_budget(&task.id, left);
            }
            let Some(worker) = run.worker_thread_id.as_deref() else {
                continue;
            };
            // Only a live run keeps the worker busy. The startup fence already ended every run of the dead
            // process, so a queue with no run behind it is stranded: nothing drains it until the next turn
            // ends, and a task that waited on it would wait on a dead run for good (a resume prompt queued
            // behind a tool approval the restart took away). Clear it and decide the task now: resume once or stop.
            if self
                .store
                .thread(worker)
                .is_ok_and(|thread| thread.active_run.is_some())
            {
                continue;
            }
            self.clear_stranded_queue(&task.id, worker);
            if task.state == "verifying" {
                let core = self.clone();
                let id = task.id.clone();
                tokio::spawn(async move { core.verify_crew_task(&id).await });
                continue;
            }
            match self
                .store
                .resume_crew_task_with(&task.id, Some(progress.clone()))
            {
                Ok(ResumeOutcome::Resumed { task, run }) => {
                    if let Err(error) = self.send_to_worker(&task, &resume_prompt(run.attempts)) {
                        tracing::warn!(%error, task = %task.id, "a crew task could not be told to resume");
                        self.stop_after_restart(&task.id, "send_failed");
                    }
                }
                // The stop writes its state change and its audit row in one transaction of its own.
                Ok(ResumeOutcome::Refused(why)) => {
                    // The one automatic resume is spent: hold the same attempt for an explicit resume instead
                    // of stopping it, so a crash loop is suppressed without dead-ending the task.
                    if why == "already_resumed" && self.can_hold_crash_loop(&task, &run) {
                        self.hold_after_restart(&task, &run, why, &progress, false);
                    } else {
                        self.stop_after_restart(&task.id, why);
                    }
                }
                Ok(ResumeOutcome::NotInFlight) => {}
                Err(error) => {
                    tracing::warn!(%error, task = %task.id, "a crew task could not be resumed");
                }
            }
        }
    }

    /// Credits the off time of the tasks waiting for a person. A held task has no budget timer across a restart and no
    /// recovery picks it up, so its minutes would otherwise count the whole window the app was off: when the lead resumes
    /// it, the remaining minutes are read from the run and that credit is what keeps them right. The credit's own audit row
    /// is the next restart's boundary (`excuse_crew_downtime`), so no off time is credited twice.
    fn excuse_held_downtime(&self, restart_at: i64) {
        let Ok(tasks) = self.store.crew_tasks_held() else {
            return;
        };
        for (task, _run) in tasks {
            let last = self
                .store
                .crew_task_last_event(&task.id)
                .ok()
                .flatten()
                .or_else(|| crate::util::parse_time(&task.updated_at))
                .unwrap_or(restart_at);
            let off = restart_at.saturating_sub(last);
            if let Err(error) = self.store.excuse_crew_downtime(&task.id, off) {
                tracing::warn!(%error, task = %task.id, "could not record a held crew task's off time");
            }
        }
    }

    /// Drops what is queued on a worker that has no run, so the restart's one resume (or its stop) is not skipped
    /// behind a message nothing will start. The resume sends its own brief; a stop ends the task.
    fn clear_stranded_queue(&self, task_id: &str, worker: &str) {
        let Ok(queued) = self.store.list_queue(worker) else {
            return;
        };
        for message in queued {
            if let Err(error) = self.store.remove_queued(&message.id) {
                tracing::warn!(%error, task = task_id, "could not clear a stranded crew message");
            }
        }
    }

    /// Stops a task the restart leaves alone: `stopped` with `engine_error`, as before, and the
    /// `crew.task.restart_stopped` row that says why.
    fn stop_after_restart(self: &Arc<Self>, task_id: &str, why: &'static str) {
        match self.store.stop_crew_after_restart(task_id, why) {
            Ok(Some(task)) => self.end_crew_task(
                &task,
                ResultState::Stopped,
                Some(StopReason::EngineError),
                match why {
                    "plan_step" => "The assigned worker was interrupted. Check its work and explicitly assign the current plan step again.",
                    "uncertain_tool_effects" => "The worker stopped with unknown writes from the interrupted turn; check its worktree before starting it again.",
                    _ => "The worker's engine stopped with an error.",
                },
                None,
            ),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, task = task_id, "a crew task could not be stopped after a restart");
            }
        }
    }

    /// Whether a task can be held for an explicit resume: only a builder or fix task that is not bound to a
    /// plan step or a merge correction. Every other task keeps its existing stop outcome.
    fn can_hold_crash_loop(&self, task: &CrewTask, run: &CrewRun) -> bool {
        let not_correction = match self.store.crew_correction_for_task(&task.id) {
            Ok(None) => true,
            Ok(Some(_)) => false,
            Err(error) => {
                tracing::warn!(
                    %error,
                    task = %task.id,
                    "refusing crash-loop hold because forge correction lookup failed"
                );
                false
            }
        };
        matches!(lane(&run.member), Lane::Builder)
            && self.store.require_unbound_crew_retry(&task.id).is_ok()
            && not_correction
    }

    /// Holds the task in `needs_person` after a repeated interruption (or unknown writes), records the honest
    /// reason the person and lead read, asks the lead about it and keeps the attempt, key and budget untouched.
    fn hold_after_restart(
        self: &Arc<Self>,
        task: &CrewTask,
        run: &CrewRun,
        why: &'static str,
        progress: &Value,
        unknown_writes: bool,
    ) {
        let mut progress = progress.clone();
        progress["attempts"] = json!(run.attempts.saturating_add(1));
        match self
            .store
            .hold_crew_after_restart(&task.id, why, progress.clone(), unknown_writes)
        {
            Ok(Some((held, interruptions))) => {
                let reason = held_reason(interruptions, &progress, unknown_writes);
                self.crew_background_task_waits(&held, &reason);
                match self.record_result(&held, ResultState::NeedsPerson, None, &reason, None) {
                    Ok(result) => self.tell_lead(run, &result),
                    Err(error) => {
                        tracing::warn!(%error, task = %held.id, "could not write a held crew task's result")
                    }
                }
                self.spawn_review_unpassed(&held.id);
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, task = %task.id, "a crew task could not be held after a restart");
            }
        }
    }

    /// The durable facts an interrupted task had when the process died: its state, attempts, newest
    /// recorded event, latest worker report and latest checkpoint request. Nothing here is inferred or invented;
    /// a field is absent when the store has nothing durable for it.
    fn last_progress(&self, task: &CrewTask, run: &CrewRun) -> Value {
        let mut progress = json!({
            "state": task.state,
            "attempts": run.attempts,
        });
        if let Some(at) = self.store.crew_task_last_event(&task.id).ok().flatten() {
            progress["last_event_at"] = json!(crate::util::format_unix(at));
        }
        if let Some(report) = self
            .store
            .crew_reports(&task.id)
            .ok()
            .and_then(|reports| reports.into_iter().next_back())
        {
            let summary = one_line(&crate::crew::redact(&report.summary), 160);
            if !summary.is_empty() {
                progress["last_report"] = json!(summary);
            }
        }
        if let Some(checkpoint) = self
            .store
            .crew_checkpoint_requests(&run.lead_thread_id)
            .ok()
            .and_then(|requests| {
                requests
                    .into_iter()
                    .rfind(|request| request.task_id == task.id)
            })
        {
            progress["checkpoint"] = json!({
                "state": if checkpoint.acknowledged_at.is_some() { "acknowledged" } else { "requested" },
                "requested_at": checkpoint.requested_at,
                "acknowledged_at": checkpoint.acknowledged_at,
                "acknowledged_by": checkpoint.acknowledged_by,
            });
        }
        progress
    }
}

/// One bounded line of observed text: whitespace collapsed and hard-capped by characters.
fn one_line(text: &str, cap: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= cap {
        collapsed
    } else {
        let mut short: String = collapsed.chars().take(cap.saturating_sub(1)).collect();
        short.push('…');
        short
    }
}

/// The held task's one-line reason: the interruption count and only the durable progress observed, phrased
/// for the person and the lead (the same text `NeedsYou` and the task's needs-person note carry).
fn held_reason(interruptions: u32, progress: &Value, unknown_writes: bool) -> String {
    let attempts = progress
        .get("attempts")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let report = progress
        .get("last_report")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let checkpoint = progress
        .get("checkpoint")
        .and_then(|entry| entry.get("state"))
        .and_then(Value::as_str);
    let noun = if attempts == 1 { "attempt" } else { "attempts" };
    let observed = match (report, checkpoint) {
        (Some(report), _) => format!("{} ({attempts} {noun})", one_line(report, 40)),
        (None, Some(state)) => format!("checkpoint {state}; {attempts} {noun}"),
        (None, None) => format!("{attempts} {noun} recorded; no report yet"),
    };
    if unknown_writes {
        format!(
            "Unknown writes; automatic resume paused. Reconcile the worktree before resuming. Last durable progress: {observed}."
        )
    } else {
        format!(
            "Automatic resume paused after {interruptions} interruptions. Last durable progress: {observed}. Resume is manual."
        )
    }
}

/// How long the timer for a task waits.
pub(in crate::crew) fn timer(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes) * 60)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use crate::crew::tests::support::harness::{Turn, brief, key, world};

    #[tokio::test]
    async fn forge_correction_store_error_fails_closed_for_crash_loop_hold_and_recovery() {
        let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
        let (started, is_err) = w.start(brief(json!({})), key()).await;
        assert!(!is_err, "{started}");
        let task_id = started["task"].as_str().unwrap().to_owned();
        let task = w.core.store.crew_task(&task_id).unwrap().unwrap();
        let run = w.core.store.crew_run(&task_id).unwrap().unwrap();
        assert!(w.core.can_hold_crash_loop(&task, &run));

        let db_path = w.core.config.data_dir.join("orbyn.sqlite3");
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE crew_forge_corrections")
            .unwrap();

        assert!(
            !w.core.can_hold_crash_loop(&task, &run),
            "store error reading forge corrections must fail closed"
        );
        w.core.recover_crew_tasks().await;
        let after = w.core.store.crew_task(&task_id).unwrap().unwrap();
        assert_eq!(after.state, task.state);
    }
}
