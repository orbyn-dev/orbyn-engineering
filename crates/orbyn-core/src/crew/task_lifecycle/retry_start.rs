//! A person's retry or reassignment of a Crew task (Crew Preview). Person only: the routes are local only and listed in
//! `changes::STATE_CHANGING`, and no Crew tool calls this.
//!
//! `crew_retry_elsewhere` is strictly for a task whose worker never ran (`could_not_start`). `crew_reassign` accepts either a
//! task that could not start OR any active non-final task, preserving all task history in SQLite via `crew_cancel_task`, and
//! asking the lead through its queue to start it again on the chosen engine.
//!
//! Order, each step failing closed: the task must exist and be eligible (`could_not_start` for retry; `could_not_start` or
//! non-final for reassign) and not belong to a background lead (else `task_busy`); an engine other than the current/refusing
//! one must be installed, on, signed in, not `reviewer_only`, and allowed to run crew workers (else `task_busy`); then the
//! cancel (preserving task/run/object/result/thread rows); then the lead follow-up, only if this call made the cancel (a task
//! already cancelled by another window is `task_busy` and the lead is not asked).

use std::sync::Arc;

use orbyn_contracts::{BriefEffect, CrewTaskRetried, EngineCrewRole, LeaseMode, ResultState};

use crate::app::Core;
use crate::crew::channel_runner::wake_observation::WakeEdge;
use crate::crew::valid_id;
use crate::error::{CoreError, Result};
use crate::host::confine::engine_refusal;

/// What the board says when a card is dropped on an engine that cannot take it.
pub const CHOSEN_ENGINE_REFUSED: &str = "That engine is not set up to run crew workers, or it is the one that refused. Pick another, or dismiss this task.";

/// What the card says when no other engine can take the task.
pub const NO_OTHER_ENGINE: &str =
    "No other engine is set up to run crew workers. Turn one on in Settings, or dismiss this task.";

impl Core {
    /// Cancels a task that could not start and asks its lead to start it again. See the module for the order.
    pub async fn crew_retry_elsewhere(
        self: &Arc<Self>,
        task_id: &str,
        actor: &str,
    ) -> Result<CrewTaskRetried> {
        self.crew_retry_with(task_id, actor, || {}).await
    }

    /// Cancels a task (either one that could not start, or an active non-final task) and asks its lead to start it again on
    /// the engine the person named. The named engine must be installed, on, signed in, not `reviewer_only`, allowed to run crew
    /// workers, and not the task's current/refusing engine.
    pub async fn crew_reassign(
        self: &Arc<Self>,
        task_id: &str,
        engine: &str,
        actor: &str,
    ) -> Result<CrewTaskRetried> {
        self.crew_retry_inner(task_id, Some(engine), actor, || {})
            .await
    }

    /// `crew_retry_elsewhere`, with a hook between the checks and the cancel, so a test can make another window act there.
    pub(in crate::crew) async fn crew_retry_with(
        self: &Arc<Self>,
        task_id: &str,
        actor: &str,
        between: impl FnOnce(),
    ) -> Result<CrewTaskRetried> {
        self.crew_retry_inner(task_id, None, actor, between).await
    }

    async fn crew_retry_inner(
        self: &Arc<Self>,
        task_id: &str,
        chosen: Option<&str>,
        actor: &str,
        between: impl FnOnce(),
    ) -> Result<CrewTaskRetried> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let task = self
            .store
            .crew_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew task {task_id}")))?;
        // The normal retry cancels first. A bound task must remain untouched
        // until the person explicitly stops it and assigns a fresh reference.
        self.store.require_unbound_crew_retry(task_id)?;
        let facts = self.flow_facts(task)?;
        let could_not_start = facts.could_not_start();
        if chosen.is_none() && !could_not_start {
            return Err(CoreError::CrewTaskBusy(
                "This task did start, so it cannot be retried on another engine.".into(),
            ));
        }
        if chosen.is_some()
            && !could_not_start
            && crate::crew::lifecycle::is_final(&facts.task.state)
        {
            return Err(CoreError::CrewTaskBusy(
                "This task has already finished, so it cannot be reassigned.".into(),
            ));
        }
        let Some(run) = facts.run.clone() else {
            return Err(CoreError::CrewTaskBusy(
                "This task has no run yet, so it cannot be retried on another engine.".into(),
            ));
        };
        if self.crew_background_lead(&run.lead_thread_id) {
            return Err(CoreError::CrewTaskBusy(
                "A background run is not retried here. Start a new run with Run now.".into(),
            ));
        }
        let current = facts
            .route
            .as_ref()
            .map(|r| r.engine.as_str().to_owned())
            .or_else(|| {
                run.worker_thread_id
                    .as_deref()
                    .and_then(|thread_id| self.store.thread(thread_id).ok())
                    .map(|thread| thread.engine)
            });
        let writes = facts.brief.as_ref().is_some_and(|b| {
            b.allowed_effects.contains(&BriefEffect::WriteLeased)
                || b.files.iter().any(|f| f.mode == LeaseMode::Write)
        });
        let project = match self.store.thread(&run.lead_thread_id) {
            Ok(thread) => Some(thread.project_id),
            Err(CoreError::NotFound(_)) => None,
            Err(err) => return Err(err),
        };
        let machine = self.crew_machine(project.as_deref()).await?;
        let another = machine.views.iter().any(|view| {
            view.worth_reading()
                && engine_refusal(view.tier, &view.family).is_none()
                && view.crew_refusal.is_none()
                && view.crew_role != EngineCrewRole::ReviewerOnly
                && (!writes || view.facts().write_block().is_none())
                && current.as_deref() != Some(view.id.as_str())
                && chosen.is_none_or(|id| id == view.id.as_str())
        });
        if !another {
            let msg = if chosen.is_some() {
                if !could_not_start && chosen == current.as_deref() {
                    "This task is already on that engine. Pick another."
                } else if could_not_start {
                    CHOSEN_ENGINE_REFUSED
                } else {
                    "That engine is not set up to run crew workers. Pick another."
                }
            } else {
                NO_OTHER_ENGINE
            };
            return Err(CoreError::CrewTaskBusy(msg.into()));
        }
        let why = if could_not_start {
            self.store
                .crew_results(task_id)?
                .into_iter()
                .rev()
                .find(|r| r.state == ResultState::NeedsPerson)
                .map(|r| crate::crew::redact(&r.summary))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let reason = if could_not_start {
            "Could not start; retried on another engine."
        } else {
            "Reassigned to another engine by the person."
        };
        between();
        let cancelled = self.crew_cancel_task(task_id, Some(reason), actor).await?;
        self.retry_after_cancel(
            cancelled.already,
            could_not_start,
            task_id,
            &run.lead_thread_id,
            current,
            chosen,
            &why,
        )
    }

    /// The lead is asked only when this call made the cancel. A task already cancelled was dismissed or retried by someone else
    /// meanwhile (another window): asking again would override the dismiss or start the task twice.
    #[allow(clippy::too_many_arguments)]
    fn retry_after_cancel(
        self: &Arc<Self>,
        already: bool,
        could_not_start: bool,
        task_id: &str,
        lead_thread_id: &str,
        current: Option<String>,
        chosen: Option<&str>,
        why: &str,
    ) -> Result<CrewTaskRetried> {
        if already {
            return Err(CoreError::CrewTaskBusy(
                "This task was already cancelled, so nothing was started again.".into(),
            ));
        }
        let on = current.map_or_else(String::new, |engine| format!(" on {engine}"));
        let ask = match chosen {
            Some(engine) => format!(
                "start it again with crew_start on the engine {engine} (give the brief that engine, assigned by the person)"
            ),
            None => "start it again with crew_start; the router now picks an engine that can run a crew worker".to_owned(),
        };
        let note = if could_not_start {
            format!(
                "Task {task_id} could not start{on}: {why} The person cancelled it and asks you to {ask}."
            )
        } else {
            format!(
                "Task {task_id}{on} was reassigned by the person. They cancelled it without losing task history and ask you to {ask}."
            )
        };
        let edge = WakeEdge::PersonRetry {
            task: task_id.to_owned(),
        };
        let lead_told = match self.enqueue_for_lead_wake(lead_thread_id, &note, edge) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "could not ask the lead to start a task again");
                false
            }
        };
        Ok(CrewTaskRetried {
            task: task_id.to_owned(),
            lead_told,
        })
    }
}
