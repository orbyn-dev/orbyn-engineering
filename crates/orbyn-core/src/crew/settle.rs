//! What follows a verification: the task passes, or fails and the loop guard names what happens
//! next (SPEC.md section 6). The worker is told only the reason a check failed, through the
//! thread's queue, after the same leak and secret checks every object that reaches a worker
//! passes (H1, H2). A result goes to the lead when the run ends or needs a person.

use std::sync::Arc;

use orbyn_contracts::{
    CrewError, CrewHash, CrewId, CrewObject, CrewResult, CrewShortText, ErrorCode, ResultState,
    ResultUsage, RunState, StopReason,
};
use serde_json::json;

use super::background_daily::DailyCheck;
use super::guard::{key_needles, refuse_leak, refuse_secret};
use super::leases::{core_author, internal, timestamp};
use super::lifecycle::Next;
use super::verify::Judgement;
use crate::app::Core;
use crate::store::{CrewRun, CrewTask};

/// The most of failure text one prompt carries.
const REASON_CHARS: usize = 2500;

/// What a task says when its checks ran and none of them could decide it. The needs-you read types such a wait by this exact
/// sentence (`checks_undecided`), so the Inbox does not title it as a question.
pub(super) const UNDECIDED_CHECKS: &str =
    "No check this version can run decided the task, so a person decides.";

fn short(text: &str) -> CrewShortText {
    let cut: String = text.chars().take(1000).collect();
    CrewShortText::new(if cut.trim().is_empty() {
        "(empty)".to_owned()
    } else {
        cut
    })
    .expect("1 to 1000 characters")
}

pub(super) fn stop_name(reason: StopReason) -> &'static str {
    match reason {
        StopReason::RepeatedFailure => "repeated_failure",
        StopReason::Budget => "budget",
        StopReason::TooManyDenials => "too_many_denials",
        StopReason::InjectionSuspected => "injection_suspected",
        StopReason::EngineError => "engine_error",
        StopReason::LeadStopped => "lead_stopped",
    }
}

/// The lead's copy of a result: data, with `&` and `<` escaped so it cannot close its wrapper.
fn lead_message(result: &CrewResult) -> String {
    let body = serde_json::to_string(&CrewObject::Result(result.clone()).to_value())
        .unwrap_or_default()
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    format!(
        "<crew-result id=\"{}\" brief=\"{}\" state=\"{}\" final=\"{}\" trust=\"data\">\n{body}\n</crew-result>",
        result.id,
        result.brief,
        super::wire_name(&result.state),
        result.r#final
    )
}

fn retry_prompt(reason: &str) -> String {
    format!(
        "Verification failed. Fix this and call crew_report again.\n\n{reason}\n\nThe core runs \
         the checks; you do not see them. Do not widen your changes beyond the paths you were given."
    )
}

/// What a worker is told when a restart lost its previous turn. It is the same brief a retry gets:
/// no lesson, no hint, no check and no part of the key, and it keeps the same thread and budget.
pub(super) fn resume_prompt(round: u32) -> String {
    format!(
        "Your previous turn was lost when Orbyn restarted. Read the repository state and continue \
         from your last verified round (round {round}). When you are done, call crew_report again. \
         The core runs the checks; you do not see them. Do not widen your changes beyond the paths \
         you were given."
    )
}

fn change_prompt(reason: &str) -> String {
    format!(
        "The same failure happened twice, so repeating the same approach will not help.\n\n{reason}\n\n\
         Take a different approach, then call crew_report again. This is the one change of \
         approach you get: if it fails the same way again, the task stops."
    )
}

impl Core {
    /// Builds the result of the task as it stands, stores it and returns it.
    pub(in crate::crew) fn record_result(
        &self,
        task: &CrewTask,
        state: ResultState,
        stop: Option<StopReason>,
        summary: &str,
        judged: Option<&Judgement>,
    ) -> Result<CrewResult, CrewError> {
        let run = self
            .store
            .crew_run(&task.id)
            .map_err(internal)?
            .ok_or_else(|| CrewError::new(ErrorCode::InvalidObject, "the task has no run"))?;
        let report = self
            .store
            .crew_reports(&task.id)
            .map_err(internal)?
            .into_iter()
            .next_back();
        let route = self
            .store
            .crew_route_decisions(&task.id)
            .map_err(internal)?
            .into_iter()
            .next_back()
            .map(|d| d.id);
        let invalid = |why: String| CrewError::new(ErrorCode::InvalidObject, why);
        let created = crate::util::unix_now();
        let minutes = crate::util::parse_time(&task.created_at).map_or(0, |at| {
            u64::try_from((created - at).max(0) / 60).unwrap_or(0)
        });
        let turns = self.store.crew_turns_spent(&task.id).ok();
        let tokens = match run.worker_thread_id.as_deref() {
            Some(tid) => self.store.thread_cumulative_tokens(tid).map_err(internal)?,
            None => crate::store::CumulativeTokens::default(),
        };
        let mut not_verified: Vec<CrewShortText> = judged
            .map(|j| j.not_verified.iter().map(|s| short(s)).collect())
            .unwrap_or_default();
        if let Some(report) = &report {
            not_verified.extend(report.not_verified.iter().cloned());
        }
        not_verified.truncate(64);
        let mut result = CrewResult {
            v: 0,
            id: CrewHash::new(format!("sha256:{}", "0".repeat(64))).map_err(invalid)?,
            crew_id: CrewId::new(task.crew_id.clone()).map_err(invalid)?,
            author: core_author(),
            created_at: timestamp(created)?,
            run_id: CrewId::new(task.run_id.clone()).map_err(invalid)?,
            brief: CrewHash::new(task.id.clone()).map_err(invalid)?,
            state,
            r#final: state.is_final(),
            stop_reason: stop,
            summary: summary.chars().take(2000).collect(),
            branch: report.as_ref().and_then(|r| r.branch.clone()),
            commit: report
                .as_ref()
                .and_then(|r| r.commit.clone())
                .or_else(|| judged.map(|j| j.commit.clone())),
            checks: judged.map(|j| j.checks.clone()).unwrap_or_default(),
            not_verified,
            attempts: u64::from(run.attempts),
            usage: ResultUsage {
                turns,
                minutes: Some(minutes),
                tokens_in: tokens.tokens_in,
                tokens_out: tokens.tokens_out,
                cost_micros: None,
            },
            route,
            report: report.map(|r| r.id),
        };
        result.validate()?;
        result.id = CrewObject::Result(result.clone()).computed_id()?;
        self.store
            .add_crew_object(&task.id, &CrewObject::Result(result.clone()))
            .map_err(internal)?;
        if result.r#final
            && let Err(error) = self.sign_run_proof(task, &result)
        {
            tracing::warn!(%error, task = %task.id, "could not sign a crew task's final run proof");
        }
        Ok(result)
    }

    /// Tells the lead, through its queue, that the run ended or needs a person.
    pub(crate) fn tell_lead(&self, run: &CrewRun, result: &CrewResult) {
        if !result.r#final && result.state != ResultState::NeedsPerson {
            return;
        }
        // A background run's lead thread runs no engine: telling it would start one.
        if self.crew_background_lead(&run.lead_thread_id) {
            return;
        }
        // A lead thread that closed its tasks is not told: its close is what cancelled them, and the note would start the
        // closed thread again. The reason is the cancel's own intent row, so a later attempt with another reason still tells it.
        if result.state == ResultState::Cancelled
            && self
                .store
                .crew_cancel_reason(run.task_id.as_str())
                .ok()
                .flatten()
                .is_some_and(|reason| reason == super::close_lead::REASON)
        {
            return;
        }
        // Held messages for the lead ride along, capped. They are recorded as sent only once the
        // prompt is accepted; if it is refused with them, the result goes alone.
        let held = self.held_for_lead(run, result.crew_id.as_str());
        let mut notice = lead_message(result);
        if result.r#final
            && let Ok(Some(task)) = self.store.crew_task(result.brief.as_str())
        {
            notice.push_str(&self.ended_worker_held_summary(&task, run));
        }
        let notice = match self.formal_goal_notice(&run.lead_thread_id, &run.task_id, notice) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "could not confirm goal ownership of the Crew result");
                return;
            }
        };
        let full = format!("{notice}{}", held.text());
        match self.runs.enqueue_crew_note(&run.lead_thread_id, &full, &[]) {
            Ok(_) => self.commit_held(&held),
            Err(first) => {
                tracing::warn!(error = %first, "could not send the lead a crew result with its held messages");
                if let Err(error) = self
                    .runs
                    .enqueue_crew_note(&run.lead_thread_id, &notice, &[])
                {
                    tracing::warn!(%error, "could not tell the lead a crew task's result");
                }
            }
        }
    }

    /// The task ends: its leases are released, the worker's run is stopped, a final result is
    /// written and the lead is told. Safe to call on a task already moved to its final state.
    pub(super) fn end_crew_task(
        self: &Arc<Self>,
        task: &CrewTask,
        state: ResultState,
        stop: Option<StopReason>,
        summary: &str,
        judged: Option<&Judgement>,
    ) {
        if let Err(error) = self.release_crew_leases(&task.id) {
            tracing::warn!(%error, "could not release a crew task's leases");
        }
        // A `crew_ask` waiting for this run's member stops waiting (H7).
        self.crew_bus.wake_all();
        let run = self.store.crew_run(&task.id).ok().flatten();
        if let Some(run) = &run
            && let Some(active) = run
                .worker_thread_id
                .as_deref()
                .and_then(|thread| self.store.thread(thread).ok())
                .and_then(|thread| thread.active_run)
        {
            let _ = self.runs.cancel(&active.id);
        }
        match self.record_result(task, state, stop, summary, judged) {
            Ok(result) => {
                if let Some(run) = &run {
                    self.tell_lead(run, &result);
                }
            }
            Err(error) => tracing::warn!(%error, "could not write a crew task's result"),
        }
        // The task is over (the worker's run above is being stopped), so its private Codex
        // home has no later turn to serve.
        self.remove_crew_codex_home(&task.id);
        // The run of a background crew that this task belongs to ends with it.
        self.crew_background_task_ended(task, state, stop);
        // A fix that ends without passing may be the last one a deferred rerun of the lanes was waiting for.
        if state != ResultState::Passed {
            self.spawn_review_unpassed(&task.id);
        }
        // A created escape check's worker ended: its proof runs, or the check fails (docs/crew/escapes.md, PR 4).
        self.spawn_escape_check_ended(&task.id);
    }

    /// Moves a task one step and swallows an invalid move: someone else (a cancel) got there.
    fn step_crew_task(&self, id: &str, to: &str, stop: Option<&str>) -> Option<CrewTask> {
        match self.store.move_crew_task(id, to, stop) {
            Ok(task) => Some(task),
            Err(error) => {
                tracing::debug!(%error, task = id, to, "a crew task did not move");
                None
            }
        }
    }

    /// The task waits for a person. `tell` queues the result for the lead; a caller that is
    /// answering the lead in the same call passes false.
    pub(super) fn crew_needs_person(self: &Arc<Self>, task_id: &str, why: &str, tell: bool) {
        if let Some(task) = self.step_crew_task(task_id, "needs_person", None) {
            // A background run waits for a person instead of running on with nobody at it.
            self.crew_background_task_waits(&task, why);
            let run = self.store.crew_run(task_id).ok().flatten();
            match self.record_result(&task, ResultState::NeedsPerson, None, why, None) {
                Ok(result) => {
                    if let (true, Some(run)) = (tell, &run) {
                        self.tell_lead(run, &result);
                    }
                }
                Err(error) => tracing::warn!(%error, "could not write a crew task's result"),
            }
            self.spawn_review_unpassed(&task.id);
        }
    }

    /// Applies a judgement to a task that is `verifying`.
    pub(super) fn settle_crew_task(self: &Arc<Self>, task_id: &str, judged: &Judgement) {
        let Ok(Some(task)) = self.store.crew_task(task_id) else {
            return;
        };
        // A check only a person can make: the task holds for that person and never passes on the checks around it.
        if judged.waiting() {
            let waits = judged.awaiting.join(", ");
            self.crew_needs_person(
                task_id,
                &format!("This task's checks include one a person makes ({waits}), so it waits for their decision."),
                true,
            );
            return;
        }
        if judged.passed() {
            let ids: Vec<String> = judged
                .evidence
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect();
            if let Ok(task) = self.store.pass_crew_task(task_id, &ids) {
                let summary = format!("{} checks passed.", judged.passes);
                self.end_crew_task(&task, ResultState::Passed, None, &summary, Some(judged));
                // A review lane, a second review or a fix that passed has more to do (see `review`).
                let (core, id) = (self.clone(), task_id.to_owned());
                tokio::spawn(async move { core.review_task_passed(&id).await });
                let (core_oracle, oracle_id) = (self.clone(), task_id.to_owned());
                tokio::spawn(
                    async move { core_oracle.crew_run_oracle_after_pass(&oracle_id).await },
                );
            }
        } else if judged.undecided() {
            self.crew_needs_person(task_id, UNDECIDED_CHECKS, true);
        } else {
            let reasons: Vec<String> = judged
                .failures
                .iter()
                .enumerate()
                .map(|(n, f)| format!("Check {} failed: {}", n + 1, f.reason))
                .collect();
            self.settle_failure(
                &task,
                &reasons.join("\n\n"),
                &judged.fingerprint(),
                Some(judged),
            );
        }
    }

    /// A failed verification, or an attempt that never reported. The task is `verifying`.
    pub(super) fn settle_failure(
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
    pub(super) fn stop_background_daily(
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
        let over_time = crate::util::parse_time(&task.created_at).is_some_and(|at| {
            let downtime = self
                .store
                .crew_run(&task.id)
                .ok()
                .flatten()
                .map_or(0, |run| run.downtime_secs);
            crate::util::unix_now()
                .saturating_sub(at)
                .saturating_sub(downtime)
                > i64::from(brief.budget.minutes) * 60
        });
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
    pub(super) fn send_to_worker_with(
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
                .is_none_or(|t| super::lifecycle::is_final(&t.state))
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
        match self.runs.enqueue(&thread, text, &[]) {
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
        super::worker_process::kill_left_behind(&thread_id, &run_id);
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
    pub(super) fn end_for_run(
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
        let redacted = super::guard::redact(&normalized);
        let detail = super::autopilot::ledger::shown_masked(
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
