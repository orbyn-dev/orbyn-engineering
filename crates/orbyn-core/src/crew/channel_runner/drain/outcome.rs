use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, BotQueueItem, BotSessionState, CrewBotConfig, CrewBotRole, DelegationOrigin,
    ProjectCrewProfile,
};
use serde_json::json;

use super::super::ReviewGateMeta;
use crate::app::Core;
use crate::crew::channel_wake::BotWakeOutcome;
use crate::crew::guard::redact;
use crate::util::new_id;

pub(super) struct TurnBudgetPause<'a> {
    pub(super) thread_id: &'a str,
    pub(super) project_id: &'a str,
    pub(super) bot_id: &'a str,
    pub(super) bot_cfg: &'a CrewBotConfig,
    pub(super) item: &'a BotQueueItem,
    pub(super) caller_thread_id: Option<&'a str>,
    pub(super) worktree_path: Option<&'a str>,
    pub(super) turn_budget: u32,
    pub(super) execution_policy: orbyn_contracts::CrewExecutionPolicy,
    pub(super) turns_used: u32,
}

impl Core {
    /// Resolves which thread receives a settled bot's outcome event/message and auto-wake note:
    /// - For `DelegationOrigin::Bot { bot_id }` (`depth = 1` helper): the calling `depth = 0`
    ///   Task Lead bot's child thread (preferring explicit `caller_thread_id`, falling back to
    ///   `persistent_child[(parent_thread_id, bot_id)]`, then `parent_thread_id`).
    /// - For `ChiefOfStaff` / `Human`: `parent_thread_id`.
    pub(in crate::crew::channel_runner) fn resolve_bot_outcome_target(
        &self,
        parent_thread_id: &str,
        origin: &DelegationOrigin,
        caller_thread_id: Option<&str>,
    ) -> String {
        if let Some(caller) = caller_thread_id {
            return caller.to_owned();
        }
        if let DelegationOrigin::Bot { bot_id } = origin {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(child_id) = reg
                .persistent_child
                .get(&(parent_thread_id.to_owned(), bot_id.clone()))
            {
                return child_id.clone();
            }
        }
        parent_thread_id.to_owned()
    }

    pub(super) fn fail_stale_profile(
        self: &Arc<Self>,
        project_id: &str,
        profile: &ProjectCrewProfile,
        candidates: Vec<(String, String)>,
    ) {
        let detail = if profile.stale_reasons.is_empty() {
            format!("state is {:?}", profile.state)
        } else {
            profile.stale_reasons.join("; ")
        };
        let reason = format!(
            "NoSilentModelSwap: Project Crew profile is {:?} ({detail}); open Project Crew Setup to confirm or reconnect providers.",
            profile.state
        );
        for (thread_id, bot_id) in candidates {
            let Ok(acq_snap) = self.crew.bot_drain.try_acquire(
                &thread_id,
                &bot_id,
                profile.max_parallel_bots.max(1),
            ) else {
                continue;
            };
            self.crew
                .channels
                .sync_bot_acquiring(&thread_id, &bot_id, &acq_snap);
            let task_id = self
                .crew
                .bot_drain
                .peek_active_item(&thread_id, &bot_id)
                .map(|item| item.task_id)
                .unwrap_or_else(|| "unknown".to_owned());
            let bot_cfg = profile.roster.iter().find(|b| b.id == bot_id);
            self.fail_acquiring(&thread_id, project_id, &bot_id, &task_id, bot_cfg, &reason);
        }
    }

    pub(super) fn pause_turn_budget_exceeded(self: &Arc<Self>, pause: TurnBudgetPause<'_>) {
        let TurnBudgetPause {
            thread_id,
            project_id,
            bot_id,
            bot_cfg,
            item,
            caller_thread_id,
            worktree_path,
            turn_budget,
            execution_policy,
            turns_used,
        } = pause;
        {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.retain_last_launch_turns(
                &item.task_id,
                crate::crew::channel_runner::LastLaunchTurns {
                    execution_policy,
                    turn_budget,
                    turns_used,
                    turn_budget_hit: true,
                },
            );
        }
        let budget_msg = format!(
            "Turn budget ({turn_budget}) reached for task '{}'. Open {}'s conversation and choose Continue to grant another turn window and resume.",
            item.task_id, bot_cfg.name
        );
        let _ = self.crew.channels.pause_bot_task(
            thread_id,
            bot_id,
            &item.task_id,
            "Stopped · turn budget".to_owned(),
            None,
            Some(budget_msg.clone()),
        );
        self.sync_session_plan_step_status(
            thread_id,
            &item.task_id,
            bot_id,
            "cancelled",
            None,
            false,
        );
        let outcome_target =
            self.resolve_bot_outcome_target(thread_id, &item.origin, caller_thread_id);
        self.post_bot_outcome_to_parent(
            &outcome_target,
            bot_id,
            &bot_cfg.name,
            bot_cfg.role,
            &item.task_id,
            None,
            worktree_path,
            "Stopped",
            None,
            Some(&budget_msg),
            None,
            item.batch_run_id.as_deref(),
        );
        self.record_cos_wake_outcome(
            &outcome_target,
            project_id,
            BotWakeOutcome {
                review_notice: None,
                bot_id: bot_id.to_owned(),
                bot_name: bot_cfg.name.clone(),
                task_id: item.task_id.clone(),
                status: "Stopped".to_owned(),
                summary: None,
                error: Some(budget_msg),
            },
        );
    }

    pub(super) fn fail_acquiring(
        self: &Arc<Self>,
        thread_id: &str,
        project_id: &str,
        bot_id: &str,
        task_id: &str,
        bot_cfg: Option<&CrewBotConfig>,
        reason: &str,
    ) {
        let scrubbed = redact(reason);
        // A queued direct message whose bot session never started is declined, not left queued.
        let _ = self.store.ack_direct_bot_messages_for_task(
            task_id,
            orbyn_contracts::DirectBotMessageStatus::Declined,
            None,
            Some(&scrubbed),
        );
        let caller_run_id = self
            .crew
            .bot_drain
            .peek_active_item(thread_id, bot_id)
            .and_then(|item| item.batch_run_id);
        let caller_thread_id = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.task_target_repo.remove(task_id);
            reg.helper_caller_by_task.remove(task_id)
        };
        let mut should_rekick = false;
        if let Ok(snap) = self
            .crew
            .bot_drain
            .abort_acquiring(thread_id, bot_id)
            .or_else(|_| {
                self.crew
                    .bot_drain
                    .settle_interrupted_turn(thread_id, bot_id, true)
            })
        {
            should_rekick = snap.state == BotSessionState::Queued
                || !self
                    .crew
                    .bot_drain
                    .queued_sessions_for_project(project_id)
                    .is_empty();
            self.crew.channels.sync_bot_finished(
                thread_id,
                bot_id,
                &snap,
                "Failed".to_owned(),
                None,
                Some(scrubbed.clone()),
            );
        }
        self.crew.channels.mark_task_failed(thread_id, task_id);
        self.sync_session_plan_step_status(thread_id, task_id, bot_id, "failed", None, false);
        let outcome_target = caller_thread_id.as_deref().unwrap_or(thread_id);
        let bot_name = bot_cfg.map_or(bot_id, |b| b.name.as_str());
        let role = bot_cfg.map_or(CrewBotRole::Custom, |b| b.role);
        self.post_bot_outcome_to_parent(
            outcome_target,
            bot_id,
            bot_name,
            role,
            task_id,
            None,
            None,
            "Failed",
            None,
            Some(&scrubbed),
            None,
            caller_run_id.as_deref(),
        );
        self.record_cos_wake_outcome(
            outcome_target,
            project_id,
            BotWakeOutcome {
                review_notice: None,
                bot_id: bot_id.to_owned(),
                bot_name: bot_name.to_owned(),
                task_id: task_id.to_owned(),
                status: "Failed".to_owned(),
                summary: None,
                error: Some(scrubbed),
            },
        );
        if should_rekick {
            self.kick_channel_drain(project_id.to_owned());
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::crew::channel_runner) fn post_bot_outcome_to_parent(
        self: &Arc<Self>,
        parent_thread_id: &str,
        bot_id: &str,
        bot_name: &str,
        role: CrewBotRole,
        task_id: &str,
        child_thread_id: Option<&str>,
        worktree: Option<&str>,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
        review_gate: Option<&ReviewGateMeta>,
        caller_run_id: Option<&str>,
    ) {
        let message_id = format!("crew-bot-{}", new_id());
        let mut payload = json!({
            "botId": bot_id,
            "botName": bot_name,
            "role": role,
            "taskId": task_id,
            "workerThreadId": child_thread_id,
            "worktree": worktree,
            "status": status,
            "summary": summary,
            "error": error,
            "messageId": message_id,
        });
        if let Some(run_id) = caller_run_id.filter(|r| !r.trim().is_empty())
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("callerRunId".to_owned(), json!(run_id));
        }
        match review_gate {
            Some(ReviewGateMeta::Required { reviewer, .. }) => {
                payload["reviewRequired"] = json!(true);
                payload["reviewerBotId"] = json!(reviewer);
            }
            Some(ReviewGateMeta::Unverified { reviewer, note }) => {
                payload["reviewRequired"] = json!(true);
                payload["reviewWarning"] = json!(note);
                if let Some(id) = reviewer {
                    payload["reviewerBotId"] = json!(id);
                }
            }
            Some(ReviewGateMeta::Decision(note)) => payload["reviewDecision"] = json!(note),
            None => {}
        }
        let custom = AgUiEvent::Custom {
            name: "crew.bot_result".to_owned(),
            value: payload,
        };
        let mut body = match (error, summary) {
            (Some(err), _) => {
                format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}: {err}")
            }
            (None, Some(sum)) if !sum.trim().is_empty() => {
                format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}:\n\n{sum}")
            }
            (None, _) => format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}."),
        };
        if let Some(gate) = review_gate {
            if let ReviewGateMeta::Decision(note) = gate {
                body = format!("**{bot_name}** (`@{bot_id}`, `{task_id}`) — {status}:\n\n{note}");
            } else {
                body.push_str(&format!("\n\n{}", gate.note()));
            }
        }
        for event in [
            custom,
            AgUiEvent::TextMessageStart {
                message_id: message_id.clone(),
                role: "assistant".to_owned(),
            },
            AgUiEvent::TextMessageContent {
                message_id: message_id.clone(),
                delta: body,
            },
            AgUiEvent::TextMessageEnd { message_id },
        ] {
            if let Err(err) = self.store.append_thread_event(parent_thread_id, &event) {
                tracing::warn!(
                    %err,
                    thread_id = parent_thread_id,
                    "could not append crew bot outcome event to parent thread"
                );
            }
        }
        // A task linked to a Counterexamples finding advances the bounded repair and independent
        // verification loop; every other task is ignored by the lookup.
        self.counterexample_task_settled(task_id);
    }
}
