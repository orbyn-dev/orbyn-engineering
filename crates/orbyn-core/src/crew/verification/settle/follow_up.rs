use std::sync::Arc;

use serde_json::json;

use orbyn_contracts::{CrewError, ErrorCode, ResultState, RunState, StopReason};

use super::{REASON_CHARS, change_prompt, retry_prompt, stop_name};
use crate::app::Core;
use crate::crew::background_daily::DailyCheck;
use crate::crew::guard::{key_needles, refuse_leak, refuse_secret};
use crate::crew::leases::internal;
use crate::crew::lifecycle::Next;
use crate::crew::verify::Judgement;
use crate::store::CrewTask;

impl Core {
    /// A failed verification, or an attempt that never reported. The task is `verifying`.
    pub(in crate::crew) fn settle_failure(
        self: &Arc<Self>,
        task: &CrewTask,
        reason: &str,
        fingerprint: &str,
        judged: Option<&Judgement>,
    ) {
        let reason: String = reason.chars().take(REASON_CHARS).collect();
        if let Some(spent) = self.spent_budget(task) {
            if let Some(task) = self.step_crew_task(&task.id, "stopped", Some("budget")) {
                self.end_crew_task(
                    &task,
                    ResultState::Stopped,
                    Some(StopReason::Budget),
                    spent,
                    judged,
                );
            }
            return;
        }
        // No engine takes a hard limit, so a run whose engine reached the crew's daily cap is cancelled here, at the
        // cap, instead of being retried: the run ends 'budget' waiting for the person, with what the engine spent
        // today shown and when the day turns (docs/crew/background-engine-start.md, PR 2).
        let daily = self.crew_background_daily_check(task);
        if !matches!(daily, DailyCheck::Clear) {
            let why = match &daily {
                DailyCheck::Cap(cap) => format!(
                    "Engine {} reached this crew's daily budget: {} of its {} turns today. The budget resets at {}.",
                    cap.engine, cap.turns, cap.cap, cap.reset
                ),
                _ => "The crew's daily budget could not be read, so the run stopped instead of going on.".to_owned(),
            };
            self.stop_background_daily(task, &why, judged);
            return;
        }
        // A new attempt would lose its plan constraints. Hold before the loop
        // guard can advance the task or enqueue a replacement worker turn.
        if let Err(error) = self.store.require_unbound_crew_retry(&task.id) {
            self.crew_needs_person(&task.id, &error.public_message(), true);
            return;
        }
        let (moved, next) = match self.store.fail_crew_verification(&task.id, fingerprint) {
            Ok(done) => done,
            Err(error) => {
                tracing::warn!(%error, "could not apply the loop guard");
                return;
            }
        };
        // The lesson source 1 reads the guard's fingerprint after it is stored: the same failure on another task of
        // this repository is what teaches it. It never changes the judgement or the task.
        if let Some(judged) = judged {
            self.learn_repeated_failure(&moved, fingerprint, judged);
        }
        match next {
            Next::Stop => self.end_crew_task(
                &moved,
                ResultState::Stopped,
                Some(StopReason::RepeatedFailure),
                "The same failure happened again after the one change of approach, so the task stopped.",
                judged,
            ),
            Next::Retry | Next::ChangeApproach => {
                let summary = format!("Verification failed; the worker retries. {reason}");
                if let Err(error) = self.record_result(&moved, ResultState::Failed, None, &summary, judged) {
                    tracing::warn!(%error, "could not write a crew task's result");
                }
                let prompt = if next == Next::ChangeApproach {
                    change_prompt(&reason)
                } else {
                    retry_prompt(&reason)
                };
                // The worker runs again before it is told, so its next report finds the task
                // `running` however fast the engine answers.
                let resumed = next == Next::Retry
                    || self.step_crew_task(&moved.id, "running", None).is_some();
                if resumed
                    && self.send_to_worker(&moved, &prompt).is_ok()
                {
                    return;
                }
                if let Some(task) =
                    self.step_crew_task(&moved.id, "stopped", Some("engine_error"))
                {
                    self.end_crew_task(
                        &task,
                        ResultState::Stopped,
                        Some(StopReason::EngineError),
                        "The worker could not be told what to fix.",
                        judged,
                    );
                }
            }
        }
    }

    /// Ends a background run and its task at the daily budget (or because it could not be read): stopped `budget`, waiting for
    /// the person, with `why` shown.
    pub(in crate::crew) fn stop_background_daily(
        self: &Arc<Self>,
        task: &CrewTask,
        why: &str,
        judged: Option<&Judgement>,
    ) {
        if let Some(run) = self.store.background_run(&task.crew_id).ok().flatten()
            && run.state == "running"
            && let Err(error) = self.store.end_background_run_daily(
                &run.id,
                why,
                self.crew_background_run_spent(task),
            )
        {
            tracing::warn!(%error, run = %run.id, "could not stop a background run at its daily cap");
        }
        if let Some(task) = self.step_crew_task(&task.id, "stopped", Some("budget")) {
            self.end_crew_task(
                &task,
                ResultState::Stopped,
                Some(StopReason::Budget),
                why,
                judged,
            );
        }
    }

    /// What a task has run past, when anything: its brief's minutes or its turns, in the plain
    /// sentence its result carries. The minutes are read first, so a task over both keeps the
    /// words the minute budget already used.
    fn spent_budget(&self, task: &CrewTask) -> Option<&'static str> {
        let Ok(Some(brief)) = self.store.crew_brief(&task.id) else {
            return None;
        };
        let over_time = match crate::util::parse_time(&task.created_at) {
            Some(at) => {
                let downtime = match self.store.crew_run(&task.id) {
                    Ok(run) => run.map_or(0, |run| run.downtime_secs),
                    Err(error) => {
                        tracing::warn!(%error, task = %task.id, "could not read crew run downtime; not stopping task for time budget");
                        return None;
                    }
                };
                crate::util::unix_now()
                    .saturating_sub(at)
                    .saturating_sub(downtime)
                    > i64::from(brief.budget.minutes) * 60
            }
            None => false,
        };
        if over_time {
            return Some("The task ran past its time budget.");
        }
        let spent = match self.store.crew_turns_spent(&task.id) {
            Ok(spent) => spent,
            Err(error) => {
                tracing::warn!(%error, task = %task.id, "could not count a task's turns; not stopping it for them");
                return None;
            }
        };
        // A background run keeps its own count of the turns a worker has had: either one running out stops the task.
        (spent >= u64::from(brief.budget.turns)
            || self.crew_background_out_of_turns(task, brief.budget.turns))
        .then_some("The task ran past its turn budget.")
    }

    /// Queues `text` on the worker's thread. It is checked for the key's text and for secrets
    /// first (H1, H2); a prompt that fails either is replaced by a plain one.
    pub(crate) fn send_to_worker(&self, task: &CrewTask, text: &str) -> Result<(), CrewError> {
        self.send_to_worker_with(task, text, || {})
    }

    /// `send_to_worker`; `between` runs after the task was found live and before the message is queued, where a test cancels it.
    pub(in crate::crew) fn send_to_worker_with(
        &self,
        task: &CrewTask,
        text: &str,
        between: impl FnOnce(),
    ) -> Result<(), CrewError> {
        let run = self
            .store
            .crew_run(&task.id)
            .map_err(internal)?
            .ok_or_else(|| CrewError::new(ErrorCode::InvalidObject, "the task has no run"))?;
        let thread = run
            .worker_thread_id
            .clone()
            .ok_or_else(|| CrewError::new(ErrorCode::InvalidObject, "the task has no worker"))?;
        // The task may have ended (a person's cancel) since the caller read it: nothing is queued for a worker of an ended task.
        let ended = || {
            self.store
                .crew_task(&task.id)
                .ok()
                .flatten()
                .is_none_or(|t| crate::crew::lifecycle::is_final(&t.state))
        };
        if ended() {
            return Err(CrewError::new(ErrorCode::RunEnded, "the task has ended"));
        }
        let needles = match self.store.crew_answer_key(&task.id).map_err(internal)? {
            Some(key) => key_needles(&key),
            None => Vec::new(),
        };
        let value = json!({ "prompt": text });
        let text = if refuse_leak(&value, &needles).is_err() || refuse_secret(&value).is_err() {
            "Verification failed. The details are withheld; fix your work and call crew_report again."
        } else {
            text
        };
        // Held messages are added by the common turn launcher, not the person's queue.
        // Enqueue acceptance alone cannot say an engine has received them.
        between();
        match self
            .runs
            .enqueue_delegated(&thread, text, &Default::default())
        {
            Ok(queued) => {
                // A cancel that landed between the check and the queue: take the message back and stop what it started.
                if ended() {
                    if let Err(error) = self.store.remove_queued(&queued.id) {
                        tracing::warn!(%error, "could not take back a retry queued for an ended crew task");
                    }
                    if let Some(active) = self.store.thread(&thread).ok().and_then(|t| t.active_run)
                        && let Err(error) = self.runs.cancel(&active.id)
                    {
                        tracing::warn!(%error, "could not stop the run a retry started for an ended crew task");
                    }
                    return Err(CrewError::new(ErrorCode::RunEnded, "the task has ended"));
                }
                Ok(())
            }
            Err(error) => Err(internal(error)),
        }
    }

    /// A worker's run ended. A report made in it is verified now, and not before: the worker
    /// cannot change files while the checks run. If it never reported, that is a failed
    /// attempt; if the run itself failed or was cancelled, the task ends.
    pub(crate) async fn crew_worker_run_ended(self: Arc<Self>, thread_id: String, run_id: String) {
        // The turn is over, so everything it started ends with it: a process the worker left behind is gone before any
        // check runs, and so cannot edit a protected file a check has read or be read out of `ps` while one runs
        // (#436, box 4). Every path below runs a check or ends the task, so the kill comes first.
        crate::crew::worker_process::kill_left_behind(&thread_id, &run_id);
        let Ok(worker_task) = self.store.crew_task_for_worker(&thread_id) else {
            return;
        };
        let Some((task, run)) = worker_task else {
            self.crew_channel_run_ended(&thread_id, &run_id).await;
            return;
        };
        let Ok(ended) = self.store.run(&run_id) else {
            return;
        };
        // One engine turn of a background run counts as it happens: on the run, and on the engine's day when the crew has a
        // daily budget (docs/crew/background-engine-start.md, PR 2).
        if let Err(why) = self.crew_background_turn_ended(&task, &thread_id) {
            self.stop_background_daily(&task, why, None);
            return;
        }
        let reported = run.last_report_run.as_deref() == Some(run_id.as_str());
        if task.state == "verifying" && reported {
            match ended.state {
                RunState::Completed => self.verify_crew_task(&task.id).await,
                _ => self.end_for_run(&task.id, ended.state, ended.error.as_deref()),
            }
            return;
        }
        // Only a task still waiting on this run's report is affected.
        if task.state != "running" || reported {
            return;
        }
        if ended.state != RunState::Completed {
            self.end_for_run(&task.id, ended.state, ended.error.as_deref());
            return;
        }
        if self
            .store
            .begin_crew_verification(&task.id, &run_id, None)
            .is_err()
        {
            return;
        }
        let Ok(Some(task)) = self.store.crew_task(&task.id) else {
            return;
        };
        let reason = "You ended your turn without calling crew_report. Report your \
                      result with crew_report when you finish.";
        self.settle_failure(&task, reason, "no_report", None);
    }

    /// The worker's run was cancelled or failed: the task ends with it.
    pub(in crate::crew) fn end_for_run(
        self: &Arc<Self>,
        task_id: &str,
        state: RunState,
        error: Option<&str>,
    ) {
        if state == RunState::Cancelled {
            if let Some(task) = self.step_crew_task(task_id, "cancelled", None) {
                // A person's cancel stops the run, so its end is that cancel's: the intent row says so.
                let person = self.store.crew_cancel_intended(task_id).unwrap_or(false);
                self.end_crew_task(
                    &task,
                    ResultState::Cancelled,
                    None,
                    if person {
                        "The person cancelled the task."
                    } else {
                        "The worker's run was cancelled."
                    },
                    None,
                );
            }
        } else if let Some(task) =
            self.step_crew_task(task_id, "stopped", Some(stop_name(StopReason::EngineError)))
        {
            let summary = self.engine_error_summary(task_id, error);
            self.end_crew_task(
                &task,
                ResultState::Stopped,
                Some(StopReason::EngineError),
                &summary,
                None,
            );
        }
    }

    fn engine_error_summary(&self, task_id: &str, error: Option<&str>) -> String {
        let Some(raw) = error.map(str::trim).filter(|s| !s.is_empty()) else {
            return "The worker's engine stopped with an error.".to_owned();
        };
        let needles = match self.store.crew_answer_key(task_id) {
            Ok(Some(key)) => key_needles(&key),
            Ok(None) => Vec::new(),
            Err(err) => {
                tracing::warn!(%err, task = task_id, "could not read crew answer key for engine error summary; withholding detail");
                return "The worker's engine stopped with an error.".to_owned();
            }
        };
        let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let redacted = crate::crew::guard::redact(&normalized);
        let detail = crate::crew::autopilot::ledger::shown_masked(
            &redacted,
            &needles,
            &crate::redaction::Redactor::default(),
        );
        format!("The worker's engine stopped with an error: {detail}")
    }

    /// The task's time budget ended while it was running: it stops, and the worker's run with
    /// it. A task already past `running` or `verifying`, or ended, is left alone.
    pub(crate) fn crew_budget_ended(self: &Arc<Self>, task_id: &str) {
        if let Some(task) = self.step_crew_task(task_id, "stopped", Some("budget")) {
            self.end_crew_task(
                &task,
                ResultState::Stopped,
                Some(StopReason::Budget),
                "The task ran past its time budget.",
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use crate::crew::tests::support::harness::{Turn, brief, key, world};

    #[tokio::test]
    async fn spent_budget_returns_none_on_crew_run_store_error() {
        let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
        let (started, is_err) = w.start(brief(json!({})), key()).await;
        assert!(!is_err, "{started}");
        let task_id = started["task"].as_str().unwrap().to_owned();
        let mut task = w.core.store.crew_task(&task_id).unwrap().unwrap();
        // Make the task look far past its time budget if downtime were silently treated as 0.
        task.created_at = "2020-01-01T00:00:00Z".into();

        let db_path = w.core.config.data_dir.join("orbyn.sqlite3");
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE crew_runs")
            .unwrap();

        assert_eq!(
            w.core.spent_budget(&task),
            None,
            "crew_run store error must not default downtime to 0 and trip time budget"
        );
    }
}
