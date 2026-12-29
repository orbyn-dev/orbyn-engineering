use orbyn_contracts::{
    BotDrainSnapshot, BotQueueItem, BotSessionState, CREW_MAX_DEPTH, CrewBotConfig,
    DelegatedBotSummary, DelegationOrigin, ProjectCrewProfile, ThreadChannelState,
};

use crate::conversation::automations::rfc3339;
use crate::crew::channel_runner::{is_writer_bot_config, parallel};
use crate::error::{CoreError, Result};
use crate::util::{new_id, unix_now};

use super::ThreadChannelService;
use super::handoff::DirectCaller;
use super::state::{TrackedTask, summary_from_config};

impl ThreadChannelService {
    /// Dispatches a live bot delegation with explicit `owned_paths` and `depth`, validating
    /// `StrictDepthOne` and non-retired session state, updating `IndependentReviewGate` flags if
    /// needed, and emitting a `ThreadChannelEvent`.
    pub fn dispatch_bot_delegation(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        self.dispatch_bot_delegation_with_origin(
            thread_id,
            profile,
            cfg,
            prompt,
            owned_paths,
            depth,
            DelegationOrigin::ChiefOfStaff,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_bot_delegation_with_origin(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
        origin: DelegationOrigin,
        batch_run_id: Option<String>,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        let task_id = format!("task-{}", new_id());
        self.dispatch_bot_delegation_with_id(
            task_id,
            thread_id,
            profile,
            cfg,
            prompt,
            owned_paths,
            depth,
            origin,
            batch_run_id,
            false,
            None,
        )
    }

    /// Enqueues a bot delegation using a caller-generated `task_id` so callers such as
    /// `crew_delegate_tool` can register the task in `ChannelWakeCoordinator` before the task
    /// becomes visible to `BotDrainScheduler`. Existing callers keep the settled-pause behavior.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::crew) fn dispatch_bot_delegation_with_id(
        &self,
        task_id: String,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
        origin: DelegationOrigin,
        batch_run_id: Option<String>,
        goal_step: bool,
        caller: Option<DirectCaller>,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        self.dispatch_bot_delegation_inner(
            task_id,
            thread_id,
            profile,
            cfg,
            prompt,
            owned_paths,
            depth,
            origin,
            batch_run_id,
            goal_step,
            caller,
            true,
        )
    }

    /// Enqueues a keyed `crew_delegate` dispatch without silently settling a paused task: a new
    /// dispatch for the same bot queues behind the paused task and reports `same_bot_paused` as
    /// advisory; only explicit human resume/retry/stop changes the paused task.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::crew) fn dispatch_bot_delegation_with_id_preserving_pause(
        &self,
        task_id: String,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
        origin: DelegationOrigin,
        batch_run_id: Option<String>,
        goal_step: bool,
        caller: Option<DirectCaller>,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        self.dispatch_bot_delegation_inner(
            task_id,
            thread_id,
            profile,
            cfg,
            prompt,
            owned_paths,
            depth,
            origin,
            batch_run_id,
            goal_step,
            caller,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_bot_delegation_inner(
        &self,
        task_id: String,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
        origin: DelegationOrigin,
        batch_run_id: Option<String>,
        goal_step: bool,
        caller: Option<DirectCaller>,
        settle_paused: bool,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        if depth > CREW_MAX_DEPTH {
            return Err(CoreError::Invalid(format!(
                "StrictDepthOne: cannot dispatch delegation at depth {depth} (max_depth = {CREW_MAX_DEPTH})"
            )));
        }
        if let Some(snap) = self.scheduler.snapshot(thread_id, &cfg.id)
            && snap.state == BotSessionState::Retired
        {
            return Err(CoreError::Invalid(format!(
                "bot session ({thread_id}, {}) is retired and cannot accept new tasks",
                cfg.id
            )));
        }

        self.scheduler.allow_goal_task(thread_id, Some(&task_id))?;
        let is_writer = cfg.worktree_isolated || !owned_paths.is_empty();

        let (state, snap, sorted_bots, handoff) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.sync_roles_from(profile);
            if settle_paused {
                self.settle_paused_for_new_dispatch(thread_id, rec, &cfg.id);
            }

            // A principal bot's own dispatch resolves its saved/global selection in drain, so it
            // carries no copied legacy fields; only an explicit override (different provider, model
            // or effort than the project bot) or a parallel slot's bound preset keeps them.
            let carries_override = parallel::requires_isolation(&task_id)
                || !profile
                    .roster
                    .iter()
                    .find(|b| b.id == cfg.id)
                    .is_some_and(|b| {
                        b.provider == cfg.provider && b.model == cfg.model && b.effort == cfg.effort
                    });
            let snap = self.scheduler.enqueue(BotQueueItem {
                task_id: task_id.clone(),
                thread_id: thread_id.to_owned(),
                project_id: profile.project_id.clone(),
                bot_id: cfg.id.clone(),
                prompt: prompt.to_owned(),
                cursor: 0,
                owned_paths: owned_paths.clone(),
                worktree_path: None,
                is_writer,
                depth,
                origin: origin.clone(),
                batch_run_id: batch_run_id.clone(),
                provider: carries_override.then(|| cfg.provider.clone()),
                model: carries_override.then(|| cfg.model.clone()),
                effort: carries_override.then_some(cfg.effort),
                enqueued_at: rfc3339(unix_now()).unwrap_or_default(),
            })?;

            let handoff = caller
                .filter(|_| {
                    depth == 1 && !goal_step && !rec.tasks.iter().any(|t| t.task_id == task_id)
                })
                .and_then(|caller| {
                    caller.queued(rec, &origin, cfg, &task_id, batch_run_id.as_deref())
                });

            // A claimed goal owns its own review and check steps at the integrated
            // revision. It must never open or certify an ordinary Team batch.
            let builder_root = !goal_step && is_writer_bot_config(cfg);
            rec.tasks.push(TrackedTask {
                task_id: task_id.clone(),
                bot_id: cfg.id.clone(),
                is_builder_root: builder_root,
                paused: false,
                reported: false,
                failed: false,
                turns_used: 0,
            });
            if builder_root {
                rec.begin_builder_work();
            }

            let mut summary = summary_from_config(
                thread_id,
                cfg,
                snap.state,
                snap.active_task_id
                    .clone()
                    .or_else(|| Some(task_id.clone())),
                snap.queue_depth,
                rec.bots.get(&cfg.id),
            );
            if snap.active_task_id.is_none() && !owned_paths.is_empty() {
                summary.owned_paths = owned_paths;
            }
            rec.bots.insert(cfg.id.clone(), summary);
            let next_state = if goal_step {
                ThreadChannelState::Dispatched
            } else {
                Self::next_state_for_dispatch(rec, &[cfg])
            };
            rec.state = next_state;
            (next_state, snap, rec.sorted_bots(), handoff)
        };

        self.emit_update(thread_id, state, sorted_bots.clone(), handoff);
        Ok((task_id, snap, sorted_bots))
    }
}
