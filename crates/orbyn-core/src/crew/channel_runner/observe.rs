use orbyn_contracts::{AgUiEvent, CrewExecutionMode, FlowSubagents, ThreadUsage};
use serde_json::Value;

use super::ChannelRunRegistry;
use crate::app::Core;
use crate::crew::flow::helpers::scrub_display_text;

impl Core {
    /// Mirrors live AG-UI tool/compaction events from a channel bot's child run onto its
    /// parent thread's `DelegatedBotSummary` and SSE stream.
    pub(crate) fn crew_channel_observe_event(
        self: &std::sync::Arc<Self>,
        child_thread_id: &str,
        event: &AgUiEvent,
    ) {
        let Some((parent_thread_id, bot_id)) = self.active_channel_bot_key(child_thread_id) else {
            return;
        };
        let is_helper_event = matches!(event, AgUiEvent::ToolCallResult { .. })
            || matches!(
                event,
                AgUiEvent::Custom { name, .. }
                    if matches!(name.as_str(), "subagent.activity" | "tool.outcome")
            );
        let live_helpers = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ChannelRunRegistry {
                active_by_child,
                goal_proofs,
                ..
            } = &mut *reg;
            if let Some(active) = active_by_child.get_mut(child_thread_id) {
                if let Some(proof) = goal_proofs.get_mut(&active.task_id) {
                    proof.observe(event);
                }
                if is_helper_event
                    && active.reports_subagents
                    && active.native_subagents.observe_event(event)
                {
                    Some((active.engine.clone(), active.native_subagents.clone()))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((engine, tracker)) = live_helpers {
            let person = self.display_redactor().ok();
            let scrub_title = |raw: &str| scrub_display_text(person.as_deref(), raw, 160);
            let scrub_engine = |raw: &str| scrub_display_text(person.as_deref(), raw, 60);
            let rows = tracker.to_rows(&engine, &scrub_title, &scrub_engine);
            self.crew.channels.record_bot_helpers(
                &parent_thread_id,
                &bot_id,
                Some(FlowSubagents::Reported),
                rows,
            );
        }
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                self.crew.channels.record_bot_tool_start(
                    &parent_thread_id,
                    &bot_id,
                    tool_call_id,
                    tool_call_name,
                );
            }
            AgUiEvent::ToolCallEnd { tool_call_id } => {
                self.crew
                    .channels
                    .record_bot_tool_end(&parent_thread_id, &bot_id, tool_call_id);
            }
            AgUiEvent::Custom { name, .. } if name == "context.compacting" => {
                let _ = self
                    .crew
                    .bot_drain
                    .begin_compacting(&parent_thread_id, &bot_id);
                self.crew
                    .channels
                    .sync_bot_compacting(&parent_thread_id, &bot_id, true);
            }
            AgUiEvent::Custom { name, .. }
                if name == "context.compacted" || name == "context.compaction_failed" =>
            {
                let _ = self
                    .crew
                    .bot_drain
                    .finish_compacting(&parent_thread_id, &bot_id);
                self.crew
                    .channels
                    .sync_bot_compacting(&parent_thread_id, &bot_id, false);
            }
            AgUiEvent::Custom { name, value } if name == "background.task.started" => {
                if let Some(task_id) = value.get("taskId").and_then(Value::as_str) {
                    let call_id = value
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("bg:{task_id}"));
                    let label = value
                        .get("command")
                        .and_then(Value::as_str)
                        .or_else(|| value.get("tool").and_then(Value::as_str))
                        .or_else(|| value.get("kind").and_then(Value::as_str))
                        .unwrap_or("background");
                    self.crew.channels.record_bot_tool_start(
                        &parent_thread_id,
                        &bot_id,
                        &call_id,
                        label,
                    );
                }
            }
            AgUiEvent::Custom { name, value } if name == "background.task.progress" => {
                let elapsed = value
                    .get("elapsedSecs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let label = if elapsed >= 60 {
                    format!("Background · {}m", elapsed / 60)
                } else {
                    format!("Background · {elapsed}s")
                };
                self.crew
                    .channels
                    .record_bot_status_progress(&parent_thread_id, &bot_id, &label);
            }
            AgUiEvent::Custom { name, value } if name == "background.task.ended" => {
                if let Some(task_id) = value.get("taskId").and_then(Value::as_str) {
                    let call_id = value
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("bg:{task_id}"));
                    self.crew
                        .channels
                        .record_bot_tool_end(&parent_thread_id, &bot_id, &call_id);
                }
            }
            AgUiEvent::Custom { name, value } if name == "tool.heartbeat" => {
                let elapsed = value
                    .get("elapsed_secs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let tool = value
                    .get("tools")
                    .and_then(Value::as_array)
                    .and_then(|tools| tools.first())
                    .and_then(Value::as_str)
                    .unwrap_or("tool");
                let duration = if elapsed >= 60 {
                    format!("{}m", elapsed / 60)
                } else {
                    format!("{elapsed}s")
                };
                let label = format!("Working · {tool} ({duration})");
                self.crew
                    .channels
                    .record_bot_status_progress(&parent_thread_id, &bot_id, &label);
            }
            _ => {}
        }
        crate::crew::stall::note_event(self, child_thread_id, event);
    }

    /// Mirrors context usage percentage from a channel bot's child run onto its parent thread,
    /// and enforces the per-task `turn_budget` (`TurnBudgetHit`) across engine steps under a
    /// finite launch policy. A continuous launch still counts steps and mirrors context, but
    /// never hits or cancels for the window.
    pub(crate) fn crew_channel_observe_usage(
        &self,
        child_thread_id: &str,
        usage: Option<&ThreadUsage>,
    ) {
        let is_post_compaction = usage.is_some_and(|u| {
            u.raw.get("compacted").is_some()
                || u.raw.get("used").is_some()
                || u.raw.pointer("/last/totalTokens").is_some()
        });
        let (parent_thread_id, bot_id, hit_budget) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(entry) = reg.active_by_child.get_mut(child_thread_id) else {
                return;
            };
            let mut hit = false;
            if usage.is_some() && !is_post_compaction {
                entry.step_count = entry.step_count.saturating_add(1);
                let effective_turns = entry
                    .turns_used
                    .saturating_add(entry.step_count.saturating_sub(1));
                if entry.execution_policy.mode == CrewExecutionMode::Finite
                    && entry.turn_budget > 0
                    && effective_turns > entry.turn_budget
                    && !entry.turn_budget_hit
                {
                    entry.turn_budget_hit = true;
                    hit = true;
                }
            }
            (entry.parent_thread_id.clone(), entry.bot_id.clone(), hit)
        };
        let percent = usage.and_then(|u| match (u.total_tokens, u.context_window) {
            (Some(total), Some(window)) if window > 0 => {
                let pct = total.saturating_mul(100) / window;
                Some(pct.min(100) as u8)
            }
            _ => None,
        });
        self.crew
            .channels
            .record_bot_context_percent(&parent_thread_id, &bot_id, percent);
        if hit_budget
            && let Ok(child) = self.store.thread(child_thread_id)
            && let Some(active_run) = child.active_run
        {
            let _ = self.runs.cancel(&active_run.id);
        }
    }

    /// Mirrors approval wait/resume transitions from a channel bot's child run onto its parent
    /// thread and `BotDrainScheduler`.
    pub(crate) fn crew_channel_observe_approval(&self, child_thread_id: &str, waiting: bool) {
        let (parent_thread_id, bot_id, changed, task_id) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(entry) = reg.active_by_child.get_mut(child_thread_id) else {
                return;
            };
            let changed = entry.waiting_approval != waiting;
            entry.waiting_approval = waiting;
            (
                entry.parent_thread_id.clone(),
                entry.bot_id.clone(),
                changed,
                waiting.then(|| entry.task_id.clone()),
            )
        };
        // Approval wait wins: a pending episode/timer cannot ask or pause while approval is open.
        if let Some(task_id) = task_id {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            crate::crew::stall::clear_task(&mut reg, &task_id);
        }
        if !changed {
            return;
        }
        if waiting {
            let _ = self
                .crew
                .bot_drain
                .mark_waiting_approval(&parent_thread_id, &bot_id);
        } else {
            let _ = self
                .crew
                .bot_drain
                .approve_waiting_task(&parent_thread_id, &bot_id);
        }
        self.crew
            .channels
            .sync_bot_approval(&parent_thread_id, &bot_id, waiting);
    }
}
