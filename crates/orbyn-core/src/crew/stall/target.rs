//! All-channel target resolution and live-event nudge for stall episodes. Split from runtime.rs so
//! every file stays under the 600-line structure cap; goal and non-goal channel workers share it.

use std::sync::Arc;

use orbyn_contracts::{AgUiEvent, BotSessionState, DelegationOrigin};

use crate::app::Core;
use crate::crew::channel_runner::ChannelRunRegistry;
use crate::util::unix_now;

#[derive(Clone)]
pub(super) struct ActiveTarget {
    pub(super) parent: String,
    pub(super) task: String,
    pub(super) project: String,
    pub(super) bot_id: String,
    pub(super) origin_human: bool,
}

pub(super) fn active_target(core: &Core, worker: &str) -> Option<ActiveTarget> {
    let reg = core
        .crew
        .channel_runs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let active = reg.active_by_child.get(worker)?;
    Some(ActiveTarget {
        parent: active.parent_thread_id.clone(),
        task: active.task_id.clone(),
        project: active.project_id.clone(),
        bot_id: active.bot_id.clone(),
        origin_human: matches!(active.origin, DelegationOrigin::Human),
    })
}

pub(super) fn task_is_goal(core: &Core, parent: &str, task: &str) -> bool {
    core.store
        .crew_goal(parent)
        .ok()
        .flatten()
        .is_some_and(|goal| goal.attempts.iter().any(|attempt| attempt.task_id == task))
}

pub(super) fn bot_queued_or_acquiring(state: &BotSessionState) -> bool {
    matches!(state, BotSessionState::Queued | BotSessionState::Acquiring)
}

pub(super) fn bot_held_or_paused(state: &BotSessionState) -> bool {
    matches!(
        state,
        BotSessionState::Paused | BotSessionState::Dormant | BotSessionState::Retired
    )
}

pub(super) fn bot_running_state(state: &BotSessionState) -> Option<&'static str> {
    match state {
        BotSessionState::Executing | BotSessionState::Compacting => Some("running"),
        BotSessionState::Queued => Some("queued"),
        BotSessionState::Acquiring => Some("acquiring"),
        BotSessionState::Paused => Some("paused"),
        BotSessionState::Dormant => Some("dormant"),
        BotSessionState::Retired => Some("retired"),
    }
}

/// Clear every episode for a parent thread on human message/steer/resume, stop, retire or archive.
pub(crate) fn clear_parent(reg: &mut ChannelRunRegistry, thread_id: &str) {
    reg.stall_episodes
        .retain(|_, state| state.parent_thread_id != thread_id);
}

/// Clear one task's episode on approval wait (approval wins) or when its run ends.
pub(crate) fn clear_task(reg: &mut ChannelRunRegistry, task_id: &str) {
    reg.stall_episodes.remove(task_id);
}

/// True when a tool call in the latest run is still open, read across the whole current run
/// so neither a long tail nor a reused child thread's old run changes the exemption. A read
/// failure is logged and falls back to no exemption.
pub(super) fn has_open_tool_call(core: &Core, worker: &str) -> bool {
    match core.store.thread_has_open_tool_call(worker) {
        Ok(open) => open,
        Err(error) => {
            tracing::warn!(%error, %worker, "could not check open worker tool calls");
            false
        }
    }
}

/// Events that can change stall evidence. Tool argument deltas, text deltas, heartbeats and
/// background progress do not trigger an evaluation by themselves; their outcome/end events do.
fn may_change_stall(event: &AgUiEvent) -> bool {
    match event {
        AgUiEvent::ToolCallStart { .. }
        | AgUiEvent::ToolCallEnd { .. }
        | AgUiEvent::ToolCallResult { .. }
        | AgUiEvent::TextMessageEnd { .. }
        | AgUiEvent::RunStarted { .. }
        | AgUiEvent::RunFinished { .. }
        | AgUiEvent::RunError { .. } => true,
        AgUiEvent::ActivitySnapshot { activity_type, .. } => activity_type == "plan",
        AgUiEvent::Custom { name, .. } => {
            name != "tool.heartbeat" && name != "background.task.progress"
        }
        _ => false,
    }
}

/// Observe one live worker event. A zero-delay yielded task lets the pump store the event before
/// evaluation, so checkpoint decisions see the failure that triggered them. The bounded timer is
/// the only sleep; no retry, replay or new run is ever started. Direct @bot/human work is outside
/// E2 and never triggers an evaluation.
pub(crate) fn note_event(core: &Arc<Core>, worker: &str, event: &AgUiEvent) {
    if !may_change_stall(event) {
        return;
    }
    let Some(target) = active_target(core, worker) else {
        return;
    };
    if target.origin_human && !task_is_goal(core, &target.parent, &target.task) {
        return;
    }
    let core = Arc::clone(core);
    let worker = worker.to_owned();
    tokio::spawn(async move {
        tokio::task::yield_now().await;
        let _ = super::runtime::evaluate(&core, &worker, unix_now()).await;
    });
}
