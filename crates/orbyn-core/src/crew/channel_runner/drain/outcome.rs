use std::sync::Arc;

use orbyn_contracts::{
    ActionKind, AgUiEvent, BotDrainSnapshot, BotSessionState, ChiefCommsMode, CrewBotConfig,
    CrewBotRole, DelegationOrigin, PolicyEffect, ProjectCrewProfile, Run, RunState,
};
use serde_json::json;

use super::super::ReviewGateMeta;
use crate::app::Core;
use crate::crew::channel_wake::BotWakeOutcome;
use crate::crew::guard::redact;
use crate::util::new_id;

pub(in crate::crew::channel_runner) struct BotOutcomePost<'a> {
    pub parent_thread_id: &'a str,
    pub bot_id: &'a str,
    pub bot_name: &'a str,
    pub role: CrewBotRole,
    pub task_id: &'a str,
    pub child_thread_id: Option<&'a str>,
    pub child_run: Option<&'a Run>,
    pub worktree: Option<&'a str>,
    pub status: &'a str,
    pub summary: Option<&'a str>,
    pub error: Option<&'a str>,
    pub review_gate: Option<&'a ReviewGateMeta>,
    pub caller_run_id: Option<&'a str>,
}

pub(super) struct FailedLaunch<'a> {
    pub(super) thread_id: &'a str,
    pub(super) project_id: &'a str,
    pub(super) bot_id: &'a str,
    pub(super) bot_name: &'a str,
    pub(super) role: CrewBotRole,
    pub(super) task_id: &'a str,
    pub(super) outcome_target: &'a str,
    pub(super) worktree_path: Option<&'a str>,
    pub(super) batch_run_id: Option<&'a str>,
    pub(super) snap: Option<&'a BotDrainSnapshot>,
    pub(super) scrubbed: String,
    pub(super) sync_plan_step_failed: bool,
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
        let snap = self
            .crew
            .bot_drain
            .abort_acquiring(thread_id, bot_id)
            .or_else(|_| {
                self.crew
                    .bot_drain
                    .settle_interrupted_turn(thread_id, bot_id, true)
            })
            .ok();
        let outcome_target = caller_thread_id.as_deref().unwrap_or(thread_id);
        let bot_name = bot_cfg.map_or(bot_id, |b| b.name.as_str());
        let role = bot_cfg.map_or(CrewBotRole::Custom, |b| b.role);
        self.settle_failed_launch(FailedLaunch {
            thread_id,
            project_id,
            bot_id,
            bot_name,
            role,
            task_id,
            outcome_target,
            worktree_path: None,
            batch_run_id: caller_run_id.as_deref(),
            snap: snap.as_ref(),
            scrubbed,
            sync_plan_step_failed: true,
        });
    }

    pub(super) fn settle_failed_launch(self: &Arc<Self>, failed: FailedLaunch<'_>) {
        let mut should_rekick = false;
        if let Some(snap) = failed.snap {
            should_rekick = snap.state == BotSessionState::Queued
                || !self
                    .crew
                    .bot_drain
                    .queued_sessions_for_project(failed.project_id)
                    .is_empty();
            self.crew.channels.sync_bot_finished(
                failed.thread_id,
                failed.bot_id,
                snap,
                "Failed".to_owned(),
                None,
                Some(failed.scrubbed.clone()),
            );
        }
        self.crew
            .channels
            .mark_task_failed(failed.thread_id, failed.task_id);
        if failed.sync_plan_step_failed {
            self.sync_session_plan_step_status(
                failed.thread_id,
                failed.task_id,
                failed.bot_id,
                "failed",
                None,
                false,
            );
        }
        self.post_bot_outcome_to_parent(BotOutcomePost {
            parent_thread_id: failed.outcome_target,
            bot_id: failed.bot_id,
            bot_name: failed.bot_name,
            role: failed.role,
            task_id: failed.task_id,
            child_thread_id: None,
            child_run: None,
            worktree: failed.worktree_path,
            status: "Failed",
            summary: None,
            error: Some(&failed.scrubbed),
            review_gate: None,
            caller_run_id: failed.batch_run_id,
        });
        self.record_cos_wake_outcome(
            failed.outcome_target,
            failed.project_id,
            BotWakeOutcome {
                review_notice: None,
                bot_id: failed.bot_id.to_owned(),
                bot_name: failed.bot_name.to_owned(),
                task_id: failed.task_id.to_owned(),
                status: "Failed".to_owned(),
                summary: None,
                error: Some(failed.scrubbed),
            },
        );
        if should_rekick {
            self.kick_channel_drain(failed.project_id.to_owned());
        }
    }

    pub(in crate::crew::channel_runner) fn post_bot_outcome_to_parent(
        self: &Arc<Self>,
        post: BotOutcomePost<'_>,
    ) {
        let BotOutcomePost {
            parent_thread_id,
            bot_id,
            bot_name,
            role,
            task_id,
            child_thread_id,
            child_run,
            worktree,
            status,
            summary,
            error,
            review_gate,
            caller_run_id,
        } = post;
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
        // Only report a fact from this exact failed child. A denied tool need not
        // have caused the failure. Never publish its target or infer a role from it.
        if status == "Failed"
            && let Some(run) = child_run
            && run.state == RunState::Failed
            && child_thread_id == Some(run.thread_id.as_str())
            && let Ok(rows) = self
                .store
                .list_audit_by_action("action.deny", child_thread_id, 1)
            && let Some(row) = rows.first()
            && row.run_id.as_deref() == Some(run.id.as_str())
            && row.decision == Some(PolicyEffect::Deny)
            && row.detail["kind"] == json!(ActionKind::Tool)
        {
            payload["parentThreadId"] = json!(parent_thread_id);
            payload["recovery"] = json!("tool_denied");
        }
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
        if self.parent_bot_outcome_is_tool_only(parent_thread_id, caller_run_id) {
            if let Err(err) = self.store.append_thread_event(parent_thread_id, &custom) {
                tracing::warn!(
                    %err,
                    thread_id = parent_thread_id,
                    "could not append crew bot outcome event to parent thread"
                );
            }
            self.counterexample_task_settled(
                task_id,
                status == "Done" && child_run.is_some_and(|run| run.state == RunState::Completed),
                worktree,
            );
            return;
        }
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
        self.counterexample_task_settled(
            task_id,
            status == "Done" && child_run.is_some_and(|run| run.state == RunState::Completed),
            worktree,
        );
    }

    fn parent_bot_outcome_is_tool_only(
        &self,
        parent_thread_id: &str,
        caller_run_id: Option<&str>,
    ) -> bool {
        if let Some(run_id) = caller_run_id.filter(|r| !r.trim().is_empty())
            && let Ok(Some(mode)) = self.store.run_chief_comms_mode(run_id)
        {
            return mode == ChiefCommsMode::ToolOnly;
        }
        let Ok(parent) = self.store.thread(parent_thread_id) else {
            return false;
        };
        if let Some(active) = parent.active_run.as_ref()
            && let Some(mode) = active.chief_comms_mode
        {
            return mode == ChiefCommsMode::ToolOnly;
        }
        self.resolve_chief_comms_mode(&parent).effective == ChiefCommsMode::ToolOnly
    }
}
