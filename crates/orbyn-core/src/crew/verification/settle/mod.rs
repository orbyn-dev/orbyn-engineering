//! What follows a verification: the task passes, or fails and the loop guard names what happens
//! next (SPEC.md section 6). The worker is told only the reason a check failed, through the
//! thread's queue, after the same leak and secret checks every object that reaches a worker
//! passes (H1, H2). A result goes to the lead when the run ends or needs a person.

use std::sync::Arc;

use crate::crew::leases::{core_author, internal, timestamp};
use crate::crew::verify::Judgement;
use orbyn_contracts::{
    CrewError, CrewHash, CrewId, CrewObject, CrewResult, CrewShortText, ErrorCode, ResultState,
    ResultUsage, StopReason,
};
mod follow_up;

use crate::app::Core;
use crate::crew::channel_runner::wake_observation::WakeEdge;
use crate::error::CoreError;
use crate::store::{CrewRun, CrewTask};

/// The most of failure text one prompt carries.
pub(super) const REASON_CHARS: usize = 2500;

/// What a task says when its checks ran and none of them could decide it. The needs-you read types such a wait by this exact
/// sentence (`checks_undecided`), so the Inbox does not title it as a question.
pub(in crate::crew) const UNDECIDED_CHECKS: &str =
    "No check this version can run decided the task, so a person decides.";

pub(in crate::crew) fn stop_name(reason: StopReason) -> &'static str {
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
pub(super) fn lead_message(result: &CrewResult) -> String {
    let body = serde_json::to_string(&CrewObject::Result(result.clone()).to_value())
        .unwrap_or_default()
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    format!(
        "<crew-result id=\"{}\" brief=\"{}\" state=\"{}\" final=\"{}\" trust=\"data\">\n{body}\n</crew-result>",
        result.id,
        result.brief,
        crate::crew::wire_name(&result.state),
        result.r#final
    )
}

pub(super) fn retry_prompt(reason: &str) -> String {
    format!(
        "Verification failed. Fix this and call crew_report again.\n\n{reason}\n\nThe core runs \
         the checks; you do not see them. Do not widen your changes beyond the paths you were given."
    )
}

/// What a worker is told when a restart lost its previous turn. It is the same brief a retry gets:
/// no lesson, no hint, no check and no part of the key, and it keeps the same thread and budget.
pub(in crate::crew) fn resume_prompt(round: u32) -> String {
    format!(
        "Your previous turn was lost when Orbyn restarted. Read the repository state and continue \
         from your last verified round (round {round}). When you are done, call crew_report again. \
         The core runs the checks; you do not see them. Do not widen your changes beyond the paths \
         you were given."
    )
}

pub(super) fn change_prompt(reason: &str) -> String {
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
        let mut not_verified: Vec<CrewShortText> = match judged {
            Some(j) => j
                .not_verified
                .iter()
                .map(|s| crate::crew::verify::short(s))
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };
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
                .is_some_and(|reason| reason == crate::crew::close_lead::REASON)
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
        let observation = self.observe_wake_before(
            &run.lead_thread_id,
            WakeEdge::FormalResult {
                task: run.task_id.clone(),
                result: result.id.to_string(),
                state: format!("{:?}", result.state),
                final_result: result.r#final,
                held: !held.is_empty(),
            },
        );
        let enqueued = match self.runs.enqueue_crew_note(&run.lead_thread_id, &full, &[]) {
            Ok(_) => {
                self.commit_held(&held);
                true
            }
            Err(first) => {
                tracing::warn!(error = %first, "could not send the lead a crew result with its held messages");
                match self
                    .runs
                    .enqueue_crew_note(&run.lead_thread_id, &notice, &[])
                {
                    Ok(_) => true,
                    Err(error) => {
                        tracing::warn!(%error, "could not tell the lead a crew task's result");
                        false
                    }
                }
            }
        };
        self.commit_wake_observation(observation, enqueued);
    }

    /// The task ends: its leases are released, the worker's run is stopped, a final result is
    /// written and the lead is told. Safe to call on a task already moved to its final state.
    pub(in crate::crew) fn end_crew_task(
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
        self.crew.bus.wake_all();
        let run = match self.store.crew_run(&task.id) {
            Ok(run) => run,
            Err(error) => {
                tracing::warn!(%error, task = %task.id, "could not read crew run while ending task");
                None
            }
        };
        if let Some(run) = &run
            && let Some(worker_thread_id) = run.worker_thread_id.as_deref()
        {
            match self.store.thread(worker_thread_id) {
                Ok(thread) => {
                    if let Some(active) = thread.active_run
                        && let Err(error) = self.runs.cancel(&active.id)
                    {
                        tracing::warn!(
                            %error,
                            run = %active.id,
                            task = %task.id,
                            "could not cancel active worker run while ending crew task"
                        );
                    }
                }
                Err(CoreError::NotFound(_)) => {}
                Err(error) => {
                    tracing::warn!(
                        %error,
                        worker_thread = worker_thread_id,
                        task = %task.id,
                        "could not read worker thread while ending crew task"
                    );
                }
            }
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
    pub(super) fn step_crew_task(
        &self,
        id: &str,
        to: &str,
        stop: Option<&str>,
    ) -> Option<CrewTask> {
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
    pub(in crate::crew) fn crew_needs_person(
        self: &Arc<Self>,
        task_id: &str,
        why: &str,
        tell: bool,
    ) {
        if let Some(task) = self.step_crew_task(task_id, "needs_person", None) {
            // A background run waits for a person instead of running on with nobody at it.
            self.crew_background_task_waits(&task, why);
            let run = match self.store.crew_run(task_id) {
                Ok(run) => run,
                Err(error) => {
                    tracing::warn!(%error, task = task_id, "could not read crew run while parking task for person");
                    None
                }
            };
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
    pub(in crate::crew) fn settle_crew_task(self: &Arc<Self>, task_id: &str, judged: &Judgement) {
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
            match self.store.pass_crew_task(task_id, &ids) {
                Ok(task) => {
                    let summary = format!("{} checks passed.", judged.passes);
                    self.end_crew_task(&task, ResultState::Passed, None, &summary, Some(judged));
                    // A review lane, a second review or a fix that passed has more to do (see `review`).
                    let (core, id) = (self.clone(), task_id.to_owned());
                    tokio::spawn(async move { core.review_task_passed(&id).await });
                    let (core_oracle, oracle_id) = (self.clone(), task_id.to_owned());
                    tokio::spawn(async move {
                        core_oracle.crew_run_oracle_after_pass(&oracle_id).await
                    });
                }
                Err(CoreError::InvalidTransition { .. }) => {
                    tracing::debug!(task = task_id, "crew task moved before it could pass");
                }
                Err(error) => {
                    tracing::warn!(%error, task = task_id, "could not pass crew task after checks succeeded");
                }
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
}
