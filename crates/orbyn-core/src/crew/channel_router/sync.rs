use orbyn_contracts::{
    BotDrainSnapshot, BotSessionState, BotToolCallSummary, DelegatedBotSummary, FlowSubagentRow,
    FlowSubagents, ThreadChannelState,
};

use super::ThreadChannelService;
use super::state::{
    MAX_ACTIVE_TOOL_CALLS, classify_tool_kind, code_workspace_lease, running_tool_status_label,
    status_label_for,
};

impl ThreadChannelService {
    fn update_bot_and_emit(
        &self,
        thread_id: &str,
        bot_id: &str,
        mutate: impl FnOnce(&mut DelegatedBotSummary) -> bool,
    ) {
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            let Some(bot) = rec.bots.get_mut(bot_id) else {
                return;
            };
            if !mutate(bot) {
                return;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
    }

    pub(in crate::crew) fn sync_review_finished(
        &self,
        thread_id: &str,
        bot_id: &str,
        status: &str,
        summary: Option<String>,
    ) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if bot.state != BotSessionState::Dormant || bot.status_label != "Checking" {
                return false;
            }
            bot.status_label = status.to_owned();
            bot.last_summary = summary;
            true
        });
    }

    /// Syncs a bot summary after one queued task that never started was removed: the task is no
    /// longer tracked, the queue depth and state follow the scheduler, and the thread returns to
    /// `Idle` when nothing is live. An active paused/executing item keeps its status label.
    pub fn sync_bot_queue_removed(
        &self,
        thread_id: &str,
        bot_id: &str,
        task_id: &str,
        snap: &BotDrainSnapshot,
    ) {
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            rec.tasks.retain(|task| task.task_id != task_id);
            let Some(bot) = rec.bots.get_mut(bot_id) else {
                return;
            };
            bot.state = snap.state;
            bot.active_task_id = snap.active_task_id.clone();
            bot.queue_depth = snap.queue_depth;
            if snap.active_task_id.is_none() {
                bot.status_label = status_label_for(snap.state);
                bot.owned_paths = snap.owned_paths.clone();
            }
            // A queued builder task that never started left no builder diff behind: rebuild the
            // flag from the tasks and reports that remain before deciding whether the channel is idle.
            rec.has_substantial_builder_diff = rec
                .tasks
                .iter()
                .any(|task| task.is_builder_root && !task.failed)
                || !rec.builder_reports.is_empty();
            if rec.state == ThreadChannelState::Dispatched
                && !rec.has_substantial_builder_diff
                && !rec.any_live_bots()
            {
                rec.state = ThreadChannelState::Idle;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
    }

    /// Syncs a bot summary when its session enters `Acquiring` and emits a live SSE event.
    pub fn sync_bot_acquiring(&self, thread_id: &str, bot_id: &str, snap: &BotDrainSnapshot) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            let task_changed = bot.active_task_id != snap.active_task_id;
            bot.state = snap.state;
            bot.status_label = "Starting".to_owned();
            bot.active_task_id = snap.active_task_id.clone();
            if task_changed {
                bot.attempt_id = snap.active_task_id.clone();
                bot.attempt_number = None;
                bot.started_at = None;
                bot.ended_at = None;
            }
            bot.queue_depth = snap.queue_depth;
            true
        });
    }

    /// Syncs a bot summary when rolled back to `Queued` due to a write-lease conflict.
    pub fn sync_bot_waiting_lease(&self, thread_id: &str, bot_id: &str, snap: &BotDrainSnapshot) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            bot.state = snap.state;
            bot.status_label = "Queued · waiting on write lease".to_owned();
            bot.queue_depth = snap.queue_depth;
            true
        });
    }

    /// Syncs a bot summary when execution starts (`Executing`), recording `worker_thread_id`,
    /// `worktree`, `owned_paths`, and `subagents`, clearing stale errors/tool calls/helpers, and emitting SSE.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_bot_executing(
        &self,
        thread_id: &str,
        bot_id: &str,
        snap: &BotDrainSnapshot,
        worker_thread_id: &str,
        worktree: Option<String>,
        owned_paths: Vec<String>,
        subagents: Option<FlowSubagents>,
    ) {
        let parent_cwd = self
            .store
            .as_deref()
            .and_then(|store| store.thread(thread_id).ok())
            .map(|thread| thread.cwd.trim().to_owned())
            .filter(|cwd| !cwd.is_empty());
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            let prev_gen = rec.workspace_generations.get(bot_id).copied();
            let Some(bot) = rec.bots.get_mut(bot_id) else {
                return;
            };
            bot.state = snap.state;
            bot.status_label = "Working".to_owned();
            bot.active_task_id = snap.active_task_id.clone();
            bot.attempt_id = snap.active_task_id.clone();
            bot.started_at = Some(crate::util::now());
            bot.ended_at = None;
            bot.queue_depth = snap.queue_depth;
            bot.worker_thread_id = Some(worker_thread_id.to_owned());
            let isolated_checkout = worktree.as_deref().map(str::trim).filter(|wt| {
                !wt.is_empty() && parent_cwd.as_deref().is_none_or(|root| *wt != root)
            });
            let high_water = prev_gen
                .or_else(|| bot.workspace.as_ref().map(|w| w.generation))
                .unwrap_or(0);
            let next_generation = match (bot.workspace.as_ref(), isolated_checkout) {
                (Some(existing), Some(wt)) if existing.checkout.as_deref() == Some(wt) => {
                    existing.generation.max(high_water).max(1)
                }
                (_, Some(_)) => high_water.saturating_add(1),
                (_, None) => high_water,
            };
            bot.workspace = isolated_checkout.and_then(|wt| {
                code_workspace_lease(&bot.bot_id, wt, parent_cwd.as_deref(), next_generation)
            });
            let recorded_gen = bot
                .workspace
                .as_ref()
                .map_or(high_water, |lease| lease.generation);
            bot.worktree = worktree;
            bot.owned_paths = owned_paths;
            bot.last_error = None;
            bot.active_tool_calls.clear();
            bot.subagents = subagents;
            bot.helpers.clear();
            rec.record_workspace_generation(bot_id, recorded_gen);
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
    }

    /// Syncs a bot summary entering or leaving `Compacting` state and emits SSE.
    pub fn sync_bot_compacting(&self, thread_id: &str, bot_id: &str, compacting: bool) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if compacting {
                bot.state = BotSessionState::Compacting;
                bot.status_label = "Compacting".to_owned();
            } else {
                bot.state = BotSessionState::Executing;
                bot.status_label = "Working".to_owned();
            }
            true
        });
    }

    /// Syncs a bot summary waiting on or resuming from approval and emits SSE.
    pub fn sync_bot_approval(&self, thread_id: &str, bot_id: &str, waiting: bool) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            bot.status_label = if waiting {
                "Waiting on approval".to_owned()
            } else {
                running_tool_status_label(&bot.active_tool_calls)
            };
            true
        });
    }

    /// Records the start of a live bot tool call (upserting by `call_id` and capping to 12 entries).
    pub fn record_bot_tool_start(
        &self,
        thread_id: &str,
        bot_id: &str,
        call_id: &str,
        tool_name: &str,
    ) {
        let kind = classify_tool_kind(tool_name);
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if let Some(existing) = bot.active_tool_calls.iter_mut().find(|tc| tc.id == call_id) {
                existing.kind = kind;
                existing.label = tool_name.to_owned();
                existing.running = true;
            } else {
                bot.active_tool_calls.push(BotToolCallSummary {
                    id: call_id.to_owned(),
                    kind,
                    label: tool_name.to_owned(),
                    running: true,
                });
                if bot.active_tool_calls.len() > MAX_ACTIVE_TOOL_CALLS {
                    let overflow = bot.active_tool_calls.len() - MAX_ACTIVE_TOOL_CALLS;
                    bot.active_tool_calls.drain(..overflow);
                }
            }
            bot.status_label = format!("Working · {tool_name}");
            true
        });
    }

    /// Marks a tracked bot tool call finished (`running = false`), restores `status_label`, and emits SSE.
    pub fn record_bot_tool_end(&self, thread_id: &str, bot_id: &str, call_id: &str) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if let Some(existing) = bot.active_tool_calls.iter_mut().find(|tc| tc.id == call_id) {
                existing.running = false;
            }
            bot.status_label = running_tool_status_label(&bot.active_tool_calls);
            true
        });
    }

    /// Updates a bot's live status label (for background task progress and tool heartbeats),
    /// emitting SSE only when the label actually changes.
    pub fn record_bot_status_progress(&self, thread_id: &str, bot_id: &str, label: &str) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if bot.status_label == label {
                return false;
            }
            bot.status_label = label.to_owned();
            true
        });
    }

    /// Updates a bot's context usage percentage (clamped to `0..=100`), emitting SSE only when changed.
    pub fn record_bot_context_percent(&self, thread_id: &str, bot_id: &str, percent: Option<u8>) {
        let clamped = percent.map(|p| p.min(100));
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if bot.context_percent == clamped {
                return false;
            }
            bot.context_percent = clamped;
            true
        });
    }

    /// Updates a bot's live attributed helper rows and subagent reporting capability, emitting SSE when changed.
    pub fn record_bot_helpers(
        &self,
        thread_id: &str,
        bot_id: &str,
        subagents: Option<FlowSubagents>,
        helpers: Vec<FlowSubagentRow>,
    ) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            let next_subagents = subagents.or(bot.subagents);
            if bot.subagents == next_subagents && bot.helpers == helpers {
                return false;
            }
            bot.subagents = next_subagents;
            bot.helpers = helpers;
            true
        });
    }

    /// Syncs a bot summary when a turn finishes, clearing stale `owned_paths` / `active_tool_calls`,
    /// updating `last_summary` / `last_error`, and emitting SSE.
    pub fn sync_bot_finished(
        &self,
        thread_id: &str,
        bot_id: &str,
        snap: &BotDrainSnapshot,
        status_label: String,
        last_summary: Option<String>,
        last_error: Option<String>,
    ) {
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            let Some(bot) = rec.bots.get_mut(bot_id) else {
                return;
            };
            let was_executing = matches!(
                bot.state,
                BotSessionState::Executing | BotSessionState::Compacting | BotSessionState::Paused
            );
            let matched_started_task = was_executing
                && bot.started_at.is_some()
                && bot.active_task_id.is_some()
                && bot.attempt_id == bot.active_task_id;
            bot.state = snap.state;
            bot.active_task_id = snap.active_task_id.clone();
            bot.queue_depth = snap.queue_depth;
            bot.owned_paths = snap.owned_paths.clone();
            bot.status_label = status_label;
            bot.active_tool_calls.clear();
            bot.last_summary = last_summary;
            bot.last_error = last_error;
            if snap.active_task_id.is_some() {
                bot.attempt_id = snap.active_task_id.clone();
                bot.attempt_number = None;
                bot.started_at = None;
                bot.ended_at = None;
            } else if matched_started_task {
                bot.ended_at = Some(crate::util::now());
            } else {
                bot.started_at = None;
                bot.ended_at = None;
            }

            if rec.state == ThreadChannelState::Dispatched
                && (!rec.has_substantial_builder_diff || rec.review_id.is_some())
                && !rec.any_live_bots()
            {
                rec.state = ThreadChannelState::Idle;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
    }
}
