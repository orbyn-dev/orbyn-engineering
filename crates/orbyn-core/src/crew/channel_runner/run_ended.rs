use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    BotSessionState, CrewBotRole, EngineStartIssueKind, RunState, ThreadChannelState,
};

use super::{BuilderStart, ReviewGateMeta, is_read_only_bot_role};
use crate::agents::driver::diagnostics;
use crate::agents::engines::start_issue;
use crate::app::Core;
use crate::crew::channel_wake::BotWakeOutcome;
use crate::crew::guard::redact;
use crate::crew::profile::ReviewerSetupError;

impl Core {
    /// Handles completion, failure, or cancellation of a channel bot's child run, settling
    /// Region B/C/D state, enforcing `IndependentReviewGate`, surfacing the outcome on the
    /// parent thread, and triggering the next drain.
    pub(crate) async fn crew_channel_run_ended(
        self: &Arc<Self>,
        child_thread_id: &str,
        run_id: &str,
    ) {
        let (active, stall_pause) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(current) = reg.active_by_child.get(child_thread_id)
                && let Some(fence) = reg.active_run_fence_by_child.get(child_thread_id)
                && fence.task_id == current.task_id
                && fence.run_id.as_deref() != Some(run_id)
            {
                tracing::debug!(
                    child_thread_id,
                    ended_run_id = run_id,
                    active_run_id = fence.run_id.as_deref(),
                    active_task_id = %current.task_id,
                    "ignoring stale channel bot run_ended for superseded run"
                );
                return;
            }
            let active = reg.remove_active_child(child_thread_id);
            if let Some(active) = &active {
                reg.retain_last_launch_turns(
                    &active.task_id,
                    crate::crew::channel_runner::LastLaunchTurns {
                        execution_policy: active.execution_policy.clone(),
                        turn_budget: active.turn_budget,
                        turns_used: active
                            .turns_used
                            .saturating_add(active.step_count.saturating_sub(1)),
                    },
                );
            }
            let stall_pause = active.as_ref().and_then(|active| {
                reg.stall_episodes
                    .remove(&active.task_id)
                    .and_then(|state| state.pause)
            });
            (active, stall_pause)
        };
        let Some(active) = active else {
            if !self.is_channel_bot_thread(child_thread_id) {
                self.crew_parent_run_ended(child_thread_id, run_id);
                // G11: a Chief reply that ends while delegated work remains leaves a structural,
                // service-attested marker; complete/none runs write nothing here.
                self.record_delegated_work_marker(child_thread_id, run_id)
                    .await;
            }
            return;
        };

        // A checkpoint asked during this run is acknowledged only from real worker events after it.
        let _ = self.reconcile_checkpoint_acks_for_worker(child_thread_id);

        let ended = self
            .store
            .run(run_id)
            .ok()
            .filter(|run| run.thread_id == child_thread_id);
        let mut run_state = ended.as_ref().map_or(RunState::Failed, |r| r.state);
        if run_state == RunState::Failed
            && let Err(error) = self.checkpoint_interrupted_bot(
                &active.project_id,
                &active.bot_id,
                &active.task_id,
                child_thread_id,
                run_id,
            )
        {
            tracing::warn!(%error, "could not checkpoint interrupted Crew worker");
        }
        let mut run_error = ended.as_ref().and_then(|r| r.error.as_deref()).map(redact);
        let summary_text = self
            .store
            .run_assistant_reply(child_thread_id, run_id)
            .ok()
            .flatten()
            .map(|text| redact(&text))
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());

        let proof = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .goal_proofs
            .remove(&active.task_id);
        let goal_step = proof.is_some();
        if run_state == RunState::Completed
            && let Some(proof) = proof
            && let Err(err) = self
                .finish_goal_attempt(
                    &active,
                    child_thread_id,
                    &proof,
                    summary_text.as_deref().unwrap_or_default(),
                )
                .await
        {
            run_state = RunState::Failed;
            run_error = Some(redact(&err.public_message()));
        }

        if !matches!(run_state, RunState::Completed | RunState::Failed) {
            let (status_label, err) = if let Some(pause) = &stall_pause {
                // E1: the one bounded stall pause, with its closed cause/summary already recorded
                // on the paused goal and the cancelled attempt below.
                tracing::info!(
                    cause = pause.cause,
                    task_id = %active.task_id,
                    "stall pause ended the channel worker run"
                );
                (pause.label.to_owned(), Some(pause.summary.clone()))
            } else {
                ("Stopped".to_owned(), run_error)
            };
            if goal_step && let Some(pause) = &stall_pause {
                self.record_goal_outcome(
                    &active.parent_thread_id,
                    &active.task_id,
                    "cancelled",
                    Some(&pause.summary),
                );
            }
            // A stall pause reports only its closed code/tool/count summary (never worker text
            // or raw arguments); other stops keep the existing engine summary.
            let reported_summary = stall_pause
                .as_ref()
                .map(|pause| pause.summary.clone())
                .or_else(|| summary_text.clone());
            let _ = self.crew.channels.pause_bot_task(
                &active.parent_thread_id,
                &active.bot_id,
                &active.task_id,
                status_label,
                reported_summary.clone(),
                err.clone(),
            );
            self.sync_session_plan_step_status(
                &active.parent_thread_id,
                &active.task_id,
                &active.bot_id,
                "cancelled",
                None,
                goal_step,
            );
            let outcome_target = self.resolve_bot_outcome_target(
                &active.parent_thread_id,
                &active.origin,
                active.caller_thread_id.as_deref(),
            );
            self.post_bot_outcome_to_parent(super::drain::BotOutcomePost {
                parent_thread_id: &outcome_target,
                bot_id: &active.bot_id,
                bot_name: &active.bot_name,
                role: active.role,
                task_id: &active.task_id,
                child_thread_id: Some(child_thread_id),
                child_run: None,
                worktree: active.worktree.as_deref(),
                status: "Stopped",
                summary: reported_summary.as_deref(),
                error: err.as_deref(),
                review_gate: None,
                caller_run_id: active.batch_run_id.as_deref(),
            });
            self.record_cos_wake_outcome(
                &outcome_target,
                &active.project_id,
                BotWakeOutcome {
                    review_notice: None,
                    bot_id: active.bot_id.clone(),
                    bot_name: active.bot_name.clone(),
                    task_id: active.task_id.clone(),
                    status: "Stopped".to_owned(),
                    summary: reported_summary,
                    error: err,
                },
            );
            self.kick_channel_drain(active.project_id);
            return;
        }

        if run_state == RunState::Completed
            && crate::crew::counterexamples::isolated_repair(&active.task_id)
            && let Err(error) = self
                .seal_repair_checkout(&active.task_id, active.worktree.as_deref())
                .await
        {
            run_state = RunState::Failed;
            run_error = Some(error.public_message());
        }

        // A scenario verdict carries no authority to approve the separate Team review batch.
        let scenario_verifier = crate::crew::counterexamples::repair_verifier(&active.task_id);
        if scenario_verifier
            && run_state == RunState::Completed
            && let Err(error) = self.confirm_scenario_verdict(
                &active.task_id,
                &active.bot_id,
                summary_text.as_deref(),
            )
        {
            run_state = RunState::Failed;
            run_error = Some(error.public_message());
        }

        // Freeze the reported revision before releasing this bot's execution slot.
        let is_builder = !goal_step
            && !is_read_only_bot_role(active.role)
            && (active.role == CrewBotRole::Builder || active.worktree_isolated);
        let finished = if is_builder
            && run_state == RunState::Completed
            && let Ok(child) = self.store.thread(child_thread_id)
        {
            Box::pin(BuilderStart::capture(&child.cwd)).await
        } else {
            None
        };
        let (snap, status_label, mut wake_status, summary, error, succeeded) = match run_state {
            RunState::Completed => {
                let snap = self
                    .crew
                    .bot_drain
                    .complete_turn(&active.parent_thread_id, &active.bot_id)
                    .or_else(|_| {
                        self.crew.bot_drain.settle_interrupted_turn(
                            &active.parent_thread_id,
                            &active.bot_id,
                            false,
                        )
                    })
                    .ok();
                let label = if snap
                    .as_ref()
                    .is_some_and(|s| s.state == BotSessionState::Queued)
                {
                    "Queued".to_owned()
                } else {
                    "Done".to_owned()
                };
                (snap, label, "Done".to_owned(), summary_text, None, true)
            }
            RunState::Failed => {
                let snap = self
                    .crew
                    .bot_drain
                    .fail_turn(&active.parent_thread_id, &active.bot_id)
                    .or_else(|_| {
                        self.crew.bot_drain.settle_interrupted_turn(
                            &active.parent_thread_id,
                            &active.bot_id,
                            true,
                        )
                    })
                    .ok();
                if let Some(err_text) = run_error.as_deref()
                    && diagnostics::is_sign_in_failure(err_text)
                    && let Ok(child) = self.store.thread(child_thread_id)
                {
                    start_issue::note_start_issue(
                        &child.engine,
                        EngineStartIssueKind::SignedOut,
                        err_text,
                    );
                }
                let err = run_error.or_else(|| Some("Bot run failed.".to_owned()));
                (
                    snap,
                    "Failed".to_owned(),
                    "Failed".to_owned(),
                    summary_text,
                    err,
                    false,
                )
            }
            _ => unreachable!("handled above"),
        };

        let reviewing = succeeded
            && !scenario_verifier
            && !goal_step
            && active.role == CrewBotRole::Reviewer
            && self
                .crew
                .channels
                .thread_bots(&active.parent_thread_id)
                .state
                == ThreadChannelState::Reviewing;
        if let Some(snap) = snap.as_ref() {
            self.crew.channels.sync_bot_finished(
                &active.parent_thread_id,
                &active.bot_id,
                snap,
                if reviewing && snap.state == BotSessionState::Dormant {
                    "Checking".into()
                } else {
                    status_label
                },
                if reviewing { None } else { summary.clone() },
                error.clone(),
            );
        } else {
            tracing::warn!(
                parent = %active.parent_thread_id,
                bot = %active.bot_id,
                task = %active.task_id,
                state = ?run_state,
                "bot drain session was already settled before channel run end; recording wake outcome anyway"
            );
        }
        let outcome_target = self.resolve_bot_outcome_target(
            &active.parent_thread_id,
            &active.origin,
            active.caller_thread_id.as_deref(),
        );

        let mut review_gate_meta = None;
        if succeeded && !goal_step {
            if is_builder {
                let _ = self.crew.channels.report_builder_task(
                    &active.parent_thread_id,
                    &active.task_id,
                    child_thread_id,
                    finished,
                );
                match self.crew_reviewer_bot_for_project(&active.project_id).await {
                    Ok(Ok(reviewer)) if reviewer.id != active.bot_id => {
                        let note = format!(
                            "IndependentReviewGate: substantial work from @{} requires independent review by @{} ({}) before closing.",
                            active.bot_id, reviewer.id, reviewer.name
                        );
                        review_gate_meta = Some(ReviewGateMeta::Required {
                            reviewer: reviewer.id,
                            note,
                        });
                    }
                    Ok(Err(err @ ReviewerSetupError::Stale { .. })) => {
                        review_gate_meta = Some(ReviewGateMeta::Unverified {
                            reviewer: None,
                            note: format!("Unverified. {err}"),
                        });
                    }
                    _ => {
                        review_gate_meta = Some(ReviewGateMeta::Unverified {
                            reviewer: None,
                            note: "No independent reviewer available. Work remains unverified."
                                .into(),
                        });
                    }
                }
                if matches!(&review_gate_meta, Some(ReviewGateMeta::Unverified { .. }))
                    && let Some((id, _)) = self.crew.channels.review_scope(&active.parent_thread_id)
                {
                    self.crew
                        .channels
                        .settle_unverified(&active.parent_thread_id, &id);
                }
            } else if reviewing
                && let Some((id, builders)) =
                    self.crew.channels.review_scope(&active.parent_thread_id)
            {
                let verdict = tokio::time::timeout(
                    Duration::from_secs(15),
                    Box::pin(self.finish_channel_review(
                        &active,
                        &id,
                        &builders,
                        summary.as_deref(),
                    )),
                )
                .await
                .unwrap_or_else(|_| Err("The checkout verification timed out.".into()));
                match verdict {
                    Ok(note) => review_gate_meta = Some(ReviewGateMeta::Decision(note)),
                    Err(reason) => {
                        self.crew
                            .channels
                            .settle_unverified(&active.parent_thread_id, &id);
                        // Unknown result statuses are rendered as Done by existing clients.
                        wake_status = "Failed".into();
                        review_gate_meta = Some(ReviewGateMeta::Unverified {
                            reviewer: Some(active.bot_id.clone()),
                            note: format!("IndependentReviewGate: unverified. {reason}"),
                        });
                    }
                }
            }
        } else if !succeeded {
            self.crew
                .channels
                .mark_task_failed(&active.parent_thread_id, &active.task_id);
            if !goal_step
                && (active.role == CrewBotRole::Builder || active.worktree_isolated)
                && !is_read_only_bot_role(active.role)
                && self
                    .crew
                    .channels
                    .review_scope(&active.parent_thread_id)
                    .is_some()
            {
                let warning = "Unverified. A parallel builder failed. Review the surviving work separately and resolve the failed task.";
                review_gate_meta = Some(ReviewGateMeta::Unverified {
                    reviewer: None,
                    note: warning.into(),
                });
            }
        }

        let review_notice = review_gate_meta.as_ref().map(|meta| meta.note().to_owned());
        if reviewing {
            self.crew.channels.sync_review_finished(
                &active.parent_thread_id,
                &active.bot_id,
                &wake_status,
                review_notice.clone().or_else(|| summary.clone()),
            );
        }

        let plan_status = if wake_status == "Done" {
            "completed"
        } else {
            "failed"
        };
        self.sync_session_plan_step_status(
            &active.parent_thread_id,
            &active.task_id,
            &active.bot_id,
            plan_status,
            summary.as_deref(),
            goal_step,
        );
        self.post_bot_outcome_to_parent(super::drain::BotOutcomePost {
            parent_thread_id: &outcome_target,
            bot_id: &active.bot_id,
            bot_name: &active.bot_name,
            role: active.role,
            task_id: &active.task_id,
            child_thread_id: Some(child_thread_id),
            child_run: ended.as_ref(),
            worktree: active.worktree.as_deref(),
            status: &wake_status,
            summary: summary.as_deref(),
            error: error.as_deref(),
            review_gate: review_gate_meta.as_ref(),
            caller_run_id: active.batch_run_id.as_deref(),
        });
        self.record_cos_wake_outcome(
            &outcome_target,
            &active.project_id,
            BotWakeOutcome {
                review_notice,
                bot_id: active.bot_id.clone(),
                bot_name: active.bot_name.clone(),
                task_id: active.task_id.clone(),
                status: wake_status,
                summary,
                error,
            },
        );
        // If this finished Task Lead bot (`depth = 0`) delegated `depth = 1` helpers during
        // `run_id`, mark its own wake batch ended so it wakes once its helpers settle.
        self.crew_parent_run_ended(child_thread_id, run_id);
        self.kick_channel_drain(active.project_id);
    }
}
