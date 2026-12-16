//! A live queue receipt, never a claim that a helper started or accepted work.
use orbyn_contracts::{RunState, ThreadChannelHandoff};

use super::{
    BotSessionState, CrewBotConfig, DelegationOrigin, ProjectCrewProfile, ThreadChannelRecord,
    bot_matches_identifier,
};
use crate::app::Core;
use crate::crew::channel_runner::is_chief_bot;
use crate::tools::mcp::McpBinding;

/// Only the single-target MCP dispatch path can supply this proof. Replays of
/// persisted queue items and dispatches carrying an origin alone cannot.
#[cfg_attr(test, derive(Clone))]
pub(in crate::crew) struct DirectCaller {
    channel: String,
    worker: String,
    run: String,
    sender: String,
    task: String,
    recipient: String,
}

impl DirectCaller {
    pub(in crate::crew) fn authenticated(
        core: &Core,
        binding: &McpBinding,
        channel: &str,
        profile: &ProjectCrewProfile,
        target: &str,
    ) -> Option<Self> {
        let scope = &binding.scope;
        let mut matches = profile
            .roster
            .iter()
            .filter(|bot| bot.enabled && !is_chief_bot(bot) && bot_matches_identifier(bot, target));
        let recipient = matches.next()?;
        if matches.next().is_some() || scope.project_id != profile.project_id {
            return None;
        }
        let worker = core.store.thread(&scope.thread_id).ok()?;
        let lifecycle = worker.lifecycle.as_ref()?;
        let run = worker.active_run.as_ref()?;
        if worker.project_id != scope.project_id
            || lifecycle.parent_thread_id.as_deref() != Some(channel)
            || lifecycle.relation.as_deref() != Some("subagent")
            || run.id != scope.run_id
            || run.thread_id != scope.thread_id
            || run.state != RunState::Running
        {
            return None;
        }
        let registry = core.crew.channel_runs.lock().ok()?;
        let active = registry.active_by_child.get(&scope.thread_id)?;
        if active.parent_thread_id != channel
            || active.project_id != scope.project_id
            || active.depth != 0
            || profile
                .roster
                .iter()
                .filter(|bot| bot.enabled && !is_chief_bot(bot) && bot.id == active.bot_id)
                .count()
                != 1
        {
            return None;
        }
        Some(Self {
            channel: channel.to_owned(),
            worker: scope.thread_id.clone(),
            run: scope.run_id.clone(),
            sender: active.bot_id.clone(),
            task: active.task_id.clone(),
            recipient: recipient.id.clone(),
        })
    }

    pub(super) fn queued(
        self,
        record: &ThreadChannelRecord,
        origin: &DelegationOrigin,
        recipient: &CrewBotConfig,
        task: &str,
        wake_run: Option<&str>,
    ) -> Option<ThreadChannelHandoff> {
        let DelegationOrigin::Bot { bot_id } = origin else {
            return None;
        };
        let sender = record.bots.get(bot_id)?;
        if [
            task,
            &self.channel,
            &self.worker,
            &self.run,
            &self.task,
            &self.sender,
            &self.recipient,
        ]
        .iter()
        .any(|id| id.trim().is_empty())
            || self.sender != *bot_id
            || self.recipient != recipient.id
            || self.sender.eq_ignore_ascii_case(&recipient.id)
            || is_chief_bot(recipient)
            || self.sender.eq_ignore_ascii_case("chief")
            || wake_run != Some(self.run.as_str())
            || sender.thread_id != self.channel
            || sender.state != BotSessionState::Executing
            || sender.worker_thread_id.as_deref() != Some(self.worker.as_str())
            || sender.active_task_id.as_deref() != Some(self.task.as_str())
            || record
                .bots
                .get(&recipient.id)
                .is_some_and(|other| other.worker_thread_id.as_ref() == Some(&self.worker))
        {
            return None;
        }
        Some(ThreadChannelHandoff {
            task_id: task.to_owned(),
            sender_bot_id: self.sender,
            recipient_bot_id: self.recipient,
            attempt_id: Some(task.to_owned()),
        })
    }
}

#[cfg(test)]
mod tests;
