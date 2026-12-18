use orbyn_contracts::{
    BotDrainSnapshot, BotQueueItem, BotSessionState, CrewBotConfig, CrewBotRole,
    CrewGlobalSettings, CrewThreadMode, DelegatedBotSummary, DelegationOrigin, ProjectCrewProfile,
    ThreadChannelState,
};

use crate::conversation::automations::rfc3339;
use crate::crew::bot_drain::HelperModelOverride;
use crate::error::{CoreError, Result};
use crate::util::{new_id, unix_now};

use super::ThreadChannelService;
use super::state::{
    ThreadChannelRecord, TrackedTask, is_builder_writer, status_label_for, summary_from_config,
};

impl ThreadChannelService {
    pub(super) fn next_state_for_dispatch(
        rec: &ThreadChannelRecord,
        targets: &[&CrewBotConfig],
    ) -> ThreadChannelState {
        if targets.iter().any(|cfg| is_builder_writer(cfg)) {
            return ThreadChannelState::Dispatched;
        }
        if rec.review_id.is_some()
            && rec.state != ThreadChannelState::Verifying
            && targets.iter().all(|cfg| cfg.role == CrewBotRole::Reviewer)
        {
            return ThreadChannelState::Reviewing;
        }
        // Read-only side work cannot supersede a pending review. In particular,
        // starting a tester never grants that bot the authority to close it.
        if matches!(
            rec.state,
            ThreadChannelState::Reviewing | ThreadChannelState::Verifying
        ) {
            return rec.state;
        }
        ThreadChannelState::Dispatched
    }

    /// Read-only view of one tracked task: state label and the last recorded error, when any.
    /// Used by dispatch-intent retransmission to report the real prior assignment without
    /// settling, resuming or otherwise mutating a paused session.
    pub(in crate::crew) fn tracked_task_state(
        &self,
        thread_id: &str,
        task_id: &str,
    ) -> Option<(String, Option<String>)> {
        let threads = self
            .threads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rec = threads.get(thread_id)?;
        let task = rec.tasks.iter().rev().find(|t| t.task_id == task_id)?;
        let state = if task.paused {
            "paused"
        } else if task.failed {
            "failed"
        } else if task.reported {
            "completed"
        } else {
            "tracked"
        };
        let reason = rec
            .bots
            .get(&task.bot_id)
            .and_then(|bot| bot.last_error.clone());
        Some((state.to_owned(), reason))
    }

    pub(super) fn settle_paused_for_new_dispatch(
        &self,
        thread_id: &str,
        rec: &mut ThreadChannelRecord,
        bot_id: &str,
    ) {
        if let Some(snap) = self.scheduler.snapshot(thread_id, bot_id)
            && snap.state == BotSessionState::Paused
        {
            let _ = self
                .scheduler
                .settle_interrupted_turn(thread_id, bot_id, false);
        }
        for task in rec
            .tasks
            .iter_mut()
            .filter(|t| t.bot_id == bot_id && t.paused)
        {
            task.paused = false;
        }
    }

    /// Resumes the latest paused task (optionally scoped to `filter_bot_id`) by re-enqueueing it
    /// onto `BotDrainScheduler` (`Paused -> Queued`) so `kick_channel_drain` acquires a slot and
    /// launches a real engine run without wedging in `Executing`.
    pub(super) fn resume_paused_task(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        global: &CrewGlobalSettings,
        recorded_mode: CrewThreadMode,
        filter_bot_id: Option<&str>,
    ) -> Result<Option<(String, String, Vec<DelegatedBotSummary>)>> {
        let configured_bot = |bot_id: &str| {
            profile
                .roster
                .iter()
                .find(|b| b.id == bot_id && b.enabled)
                .or_else(|| {
                    global
                        .default_roster
                        .iter()
                        .find(|b| b.id == bot_id && b.enabled)
                })
        };
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        rec.sync_roles_from(profile);
        let Some((task_id, bot_id)) = rec
            .tasks
            .iter()
            .rev()
            .find(|t| t.paused && filter_bot_id.is_none_or(|id| t.bot_id == id))
            .map(|t| (t.task_id.clone(), t.bot_id.clone()))
        else {
            return Ok(None);
        };

        let resume_prompt = format!(
            "Continue task `{task_id}` from where you stopped and finish the remaining work."
        );
        let snap = if let Some(existing) = self.scheduler.snapshot(thread_id, &bot_id) {
            if existing.state == BotSessionState::Paused {
                self.scheduler
                    .requeue_paused(thread_id, &bot_id, Some(resume_prompt))?
            } else if let Some(cfg) = configured_bot(&bot_id) {
                self.enqueue_for_bot(
                    thread_id,
                    &profile.project_id,
                    cfg,
                    task_id.clone(),
                    &resume_prompt,
                )?
            } else {
                return Err(CoreError::Invalid(format!(
                    "bot '{bot_id}' for paused task '{task_id}' is disabled or removed"
                )));
            }
        } else if let Some(cfg) = configured_bot(&bot_id) {
            self.enqueue_for_bot(
                thread_id,
                &profile.project_id,
                cfg,
                task_id.clone(),
                &resume_prompt,
            )?
        } else {
            return Err(CoreError::Invalid(format!(
                "bot '{bot_id}' for paused task '{task_id}' is disabled or removed"
            )));
        };

        if let Some(paused_task) = rec
            .tasks
            .iter_mut()
            .rev()
            .find(|t| t.task_id == task_id && t.paused)
        {
            paused_task.paused = false;
            // Explicit user "continue" grants a fresh turn budget window.
            paused_task.turns_used = 0;
        }
        if let Some(summary) = rec.bots.get_mut(&bot_id) {
            summary.state = snap.state;
            summary.status_label = status_label_for(snap.state);
            summary.active_task_id = snap
                .active_task_id
                .clone()
                .or_else(|| Some(task_id.clone()));
            summary.queue_depth = snap.queue_depth;
            summary.active_tool_calls.clear();
            summary.last_error = None;
        }
        rec.last_mode = Some(recorded_mode);
        if let Some(cfg) = configured_bot(&bot_id) {
            if is_builder_writer(cfg) {
                rec.begin_builder_work();
            }
            rec.state = Self::next_state_for_dispatch(rec, &[cfg]);
        } else {
            rec.state = ThreadChannelState::Dispatched;
        }
        Ok(Some((task_id, bot_id, rec.sorted_bots())))
    }

    /// Explicit Continue for a paused bot session in a direct conversation: resumes the paused
    /// task with the person's own text as its next prompt and never touches another bot or the Chief.
    pub fn continue_paused_bot(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
    ) -> Result<Option<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)>> {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        rec.sync_roles_from(profile);
        let Some(task_id) = rec
            .tasks
            .iter()
            .rev()
            .find(|t| t.bot_id == cfg.id && t.paused)
            .map(|t| t.task_id.clone())
        else {
            return Ok(None);
        };
        let snap = self
            .scheduler
            .requeue_paused(thread_id, &cfg.id, Some(prompt.to_owned()))?;
        if let Some(paused_task) = rec
            .tasks
            .iter_mut()
            .rev()
            .find(|t| t.task_id == task_id && t.paused)
        {
            paused_task.paused = false;
            paused_task.turns_used = 0;
        }
        if let Some(summary) = rec.bots.get_mut(&cfg.id) {
            summary.state = snap.state;
            summary.status_label = status_label_for(snap.state);
            summary.active_task_id = snap
                .active_task_id
                .clone()
                .or_else(|| Some(task_id.clone()));
            summary.queue_depth = snap.queue_depth;
            summary.active_tool_calls.clear();
            summary.last_error = None;
        }
        if is_builder_writer(cfg) {
            rec.begin_builder_work();
        }
        rec.state = Self::next_state_for_dispatch(rec, &[cfg]);
        let state = rec.state;
        let bots = rec.sorted_bots();
        drop(threads);
        self.emit(thread_id, state, bots.clone());
        Ok(Some((task_id, snap, bots)))
    }
    /// Atomically validates and dispatches tasks to `targets`, updating `IndependentReviewGate`
    /// tracking whenever any builder/writer bot is dispatched.
    pub(super) fn dispatch_to_bots(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        targets: &[&CrewBotConfig],
        prompt: &str,
        last_mode: Option<CrewThreadMode>,
    ) -> Result<(ThreadChannelState, Vec<String>, Vec<DelegatedBotSummary>)> {
        // Pre-validate that no target session is Retired before enqueueing any of them.
        for cfg in targets {
            if let Some(snap) = self.scheduler.snapshot(thread_id, &cfg.id)
                && snap.state == BotSessionState::Retired
            {
                return Err(CoreError::Invalid(format!(
                    "bot session ({thread_id}, {}) is retired and cannot accept new tasks",
                    cfg.id
                )));
            }
        }

        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        rec.sync_roles_from(profile);
        if let Some(mode) = last_mode {
            rec.last_mode = Some(mode);
        }

        let mut bot_ids = Vec::with_capacity(targets.len());
        for cfg in targets {
            let task_id = format!("task-{}", new_id());
            self.settle_paused_for_new_dispatch(thread_id, rec, &cfg.id);
            let snap =
                self.enqueue_for_bot(thread_id, &profile.project_id, cfg, task_id.clone(), prompt)?;
            let builder_root = is_builder_writer(cfg);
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
            let summary = summary_from_config(
                thread_id,
                cfg,
                snap.state,
                snap.active_task_id.or(Some(task_id)),
                snap.queue_depth,
                rec.bots.get(&cfg.id),
            );
            rec.bots.insert(cfg.id.clone(), summary);
            bot_ids.push(cfg.id.clone());
        }
        let next_state = Self::next_state_for_dispatch(rec, targets);
        rec.state = next_state;
        Ok((next_state, bot_ids, rec.sorted_bots()))
    }

    pub(super) fn enqueue_for_bot(
        &self,
        thread_id: &str,
        project_id: &str,
        cfg: &CrewBotConfig,
        task_id: String,
        prompt: &str,
    ) -> Result<BotDrainSnapshot> {
        self.scheduler.enqueue(BotQueueItem {
            task_id,
            thread_id: thread_id.to_owned(),
            project_id: project_id.to_owned(),
            bot_id: cfg.id.clone(),
            prompt: prompt.to_owned(),
            cursor: 0,
            owned_paths: Vec::new(),
            worktree_path: None,
            is_writer: cfg.worktree_isolated,
            depth: 0,
            origin: DelegationOrigin::Human,
            batch_run_id: None,
            // The bot's saved/global selection is resolved in drain from the current profile, so
            // a human/resume/reply dispatch carries no copied legacy fields as an override.
            provider: None,
            model: None,
            effort: None,
            enqueued_at: rfc3339(unix_now()).unwrap_or_default(),
        })
    }

    /// Pauses an active bot task (e.g. on user `Stop bot`, `TurnBudgetHit`, or interrupted run)
    /// so deterministic `"continue"` can resume it, updating summary fields and emitting SSE.
    pub fn pause_bot_task(
        &self,
        thread_id: &str,
        bot_id: &str,
        task_id: &str,
        status_label: String,
        last_summary: Option<String>,
        last_error: Option<String>,
    ) -> Option<BotDrainSnapshot> {
        let snap = self.scheduler.stop_bot(thread_id, bot_id).ok()?;
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.get_mut(thread_id)?;
            if snap.state == BotSessionState::Paused
                && let Some(task) = rec.tasks.iter_mut().rev().find(|t| t.task_id == task_id)
            {
                task.paused = true;
            }
            if let Some(bot) = rec.bots.get_mut(bot_id) {
                bot.state = snap.state;
                bot.active_task_id = snap.active_task_id.clone();
                bot.queue_depth = snap.queue_depth;
                bot.owned_paths = snap.owned_paths.clone();
                bot.status_label = status_label;
                bot.active_tool_calls.clear();
                if last_summary.is_some() {
                    bot.last_summary = last_summary;
                }
                bot.last_error = last_error;
            }
            if rec.known_roles.get(bot_id) == Some(&CrewBotRole::Reviewer)
                && matches!(
                    rec.state,
                    ThreadChannelState::Reviewing | ThreadChannelState::Verifying
                )
            {
                rec.reviewer_approved = false;
                rec.checks_passed = false;
                rec.state = ThreadChannelState::Idle;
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
        Some(snap)
    }

    /// Records a started turn for `task_id` and returns the updated total turn count for that task.
    pub fn record_task_turn_started(&self, thread_id: &str, task_id: &str) -> u32 {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let Some(rec) = threads.get_mut(thread_id) else {
            return 1;
        };
        let Some(task) = rec.tasks.iter_mut().rev().find(|t| t.task_id == task_id) else {
            return 1;
        };
        task.turns_used = task.turns_used.saturating_add(1);
        task.turns_used
    }

    /// Reads how many turns `task_id` has spent since dispatch or last user `"continue"`.
    pub fn task_turns_used(&self, thread_id: &str, task_id: &str) -> u32 {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        threads
            .get(thread_id)
            .and_then(|rec| {
                rec.tasks
                    .iter()
                    .rev()
                    .find(|t| t.task_id == task_id)
                    .map(|t| t.turns_used)
            })
            .unwrap_or(0)
    }

    /// Marks `task_id` as failed; if no non-failed builder root tasks remain and no bots are live,
    /// releases `has_substantial_builder_diff` and settles `Dispatched -> Idle`.
    pub fn mark_task_failed(&self, thread_id: &str, task_id: &str) {
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            let failed_role = rec
                .tasks
                .iter_mut()
                .rev()
                .find(|t| t.task_id == task_id)
                .map(|task| {
                    task.failed = true;
                    task.paused = false;
                    (
                        task.is_builder_root,
                        rec.known_roles.get(&task.bot_id).copied(),
                    )
                });
            let failed_reviewer = matches!(failed_role, Some((_, Some(CrewBotRole::Reviewer))));
            let failed_builder = matches!(failed_role, Some((true, _)));
            if failed_builder {
                rec.builder_reports.remove(task_id);
            }
            let any_surviving_builder = rec.tasks.iter().any(|t| t.is_builder_root && !t.failed);
            if failed_reviewer
                && matches!(
                    rec.state,
                    ThreadChannelState::Reviewing | ThreadChannelState::Verifying
                )
            {
                rec.reviewer_approved = false;
                rec.checks_passed = false;
                rec.state = ThreadChannelState::Idle;
                Some((rec.state, rec.sorted_bots()))
            } else if failed_builder
                && any_surviving_builder
                && rec.state == ThreadChannelState::Dispatched
                && rec
                    .tasks
                    .iter()
                    .filter(|t| t.is_builder_root && !t.failed)
                    .all(|t| t.reported)
            {
                // A failed last sibling has no success callback. Keep surviving work
                // available to a later reviewer, explicitly unverified meanwhile.
                rec.review_id = Some(new_id());
                rec.reviewer_approved = false;
                rec.checks_passed = false;
                rec.state = ThreadChannelState::Idle;
                Some((rec.state, rec.sorted_bots()))
            } else if rec.has_substantial_builder_diff && !any_surviving_builder {
                rec.has_substantial_builder_diff = false;
                if rec.state == ThreadChannelState::Dispatched && !rec.any_live_bots() {
                    rec.state = ThreadChannelState::Idle;
                    Some((rec.state, rec.sorted_bots()))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((state, bots)) = payload {
            self.emit(thread_id, state, bots);
        }
    }

    /// Implements Region C `Failed -> Running` retry or reassignment on `ThreadChannelService`,
    /// re-enqueueing the failed task onto `target_bot` and emitting a live SSE update.
    pub fn retry_or_reassign_failed_task(
        &self,
        thread_id: &str,
        failed_bot_id: &str,
        target_bot: &CrewBotConfig,
        profile: &ProjectCrewProfile,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        let reassign_to = (target_bot.id != failed_bot_id).then_some(target_bot.id.as_str());
        let (task_id, snap) = self.scheduler.retry_failed_task(
            thread_id,
            failed_bot_id,
            reassign_to,
            Some(target_bot),
            override_cfg,
        )?;
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.sync_roles_from(profile);
            let builder_root = is_builder_writer(target_bot);
            if let Some(task) = rec.tasks.iter_mut().rev().find(|t| t.task_id == task_id) {
                task.bot_id = target_bot.id.clone();
                task.is_builder_root = builder_root;
                task.failed = false;
                task.paused = false;
                task.reported = false;
                task.turns_used = 0;
            } else {
                rec.tasks.push(TrackedTask {
                    task_id: task_id.clone(),
                    bot_id: target_bot.id.clone(),
                    is_builder_root: builder_root,
                    paused: false,
                    reported: false,
                    failed: false,
                    turns_used: 0,
                });
            }
            if builder_root {
                rec.begin_builder_work();
            }
            let mut summary = summary_from_config(
                thread_id,
                target_bot,
                snap.state,
                snap.active_task_id
                    .clone()
                    .or_else(|| Some(task_id.clone())),
                snap.queue_depth,
                rec.bots.get(&target_bot.id),
            );
            summary.last_error = None;
            rec.bots.insert(target_bot.id.clone(), summary);
            let next_state = Self::next_state_for_dispatch(rec, &[target_bot]);
            rec.state = next_state;
            (next_state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots.clone());
        Ok((task_id, snap, bots))
    }
}
