use orbyn_contracts::{
    CrewBotConfig, CrewGlobalSettings, CrewThreadMode, ProjectCrewProfile, ProjectCrewProfileState,
    ThreadChannelState, ThreadPostDecision, ThreadPostRequest, ThreadRouteTarget,
};

use crate::crew::channel_runner::is_writer_bot_config;
use crate::error::{CoreError, Result};

use super::ThreadChannelService;
use super::mentions::{
    bot_matches_identifier, has_everyone_mention, is_continue_command, resolve_mentioned_bots,
};
use super::state::summary_from_config;

impl ThreadChannelService {
    /// The person always speaks to the parent. Mentions and old drawer hints
    /// are part of their request, never permission to enqueue or resume a bot.
    pub(crate) fn post_person(
        &self,
        thread_id: &str,
        request: &ThreadPostRequest,
        profile: &ProjectCrewProfile,
        global: &CrewGlobalSettings,
    ) -> Result<ThreadPostDecision> {
        self.route(thread_id, request, profile, global, false)
    }

    /// Routes a posted message through Region B, enforcing `NoSilentModelSwap`, `SetupGate`,
    /// `DeterministicFirst`, and `NoSidebarSpam`.
    pub fn post(
        &self,
        thread_id: &str,
        request: &ThreadPostRequest,
        profile: &ProjectCrewProfile,
        global: &CrewGlobalSettings,
    ) -> Result<ThreadPostDecision> {
        self.route(thread_id, request, profile, global, true)
    }

    fn route(
        &self,
        thread_id: &str,
        request: &ThreadPostRequest,
        profile: &ProjectCrewProfile,
        global: &CrewGlobalSettings,
        allow_dispatch: bool,
    ) -> Result<ThreadPostDecision> {
        if thread_id.trim().is_empty() {
            return Err(CoreError::Invalid("thread_id must not be empty".into()));
        }

        let effective_mode = request
            .mode
            .or(profile.default_thread_mode)
            .unwrap_or(global.default_thread_mode);
        let recorded_mode = if request.run_solo_once {
            CrewThreadMode::Solo
        } else {
            effective_mode
        };
        // An explicit Solo turn may carry no text: the post records the mode (or an
        // attachment-only send), and Team mode still requires a message to route.
        if request.text.trim().is_empty() && recorded_mode != CrewThreadMode::Solo {
            return Err(CoreError::Invalid("message text must not be empty".into()));
        }

        // Solo mode (including `run_solo_once`) bypasses Crew setup gate and bot dispatch,
        // routing directly to CoSDirect. Never overwrite an active Dispatched/Reviewing/Verifying flow.
        if recorded_mode == CrewThreadMode::Solo
            || (!allow_dispatch && profile.state == ProjectCrewProfileState::Ready)
        {
            let (state, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.entry(thread_id.to_owned()).or_default();
                rec.sync_roles_from(profile);
                rec.last_mode = Some(recorded_mode);
                if !rec.is_in_active_engineering_flow() {
                    rec.state = ThreadChannelState::CoSDirect;
                }
                (rec.state, rec.sorted_bots())
            };
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::CoSDirect,
                llm_routing_calls: 0,
                stale_reasons: if request.run_solo_once
                    && profile.state != ProjectCrewProfileState::Ready
                {
                    profile.stale_reasons.clone()
                } else {
                    Vec::new()
                },
                delegated_bots: bots,
            });
        }

        // Team mode: enforce SetupGate & NoSilentModelSwap when profile != Ready.
        if profile.state != ProjectCrewProfileState::Ready {
            let (target, desired_state) =
                (ThreadRouteTarget::SetupGate, ThreadChannelState::SetupGate);
            let (state, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.entry(thread_id.to_owned()).or_default();
                rec.sync_roles_from(profile);
                rec.last_mode = Some(recorded_mode);
                if !rec.is_in_active_engineering_flow() {
                    rec.state = desired_state;
                }
                (rec.state, rec.sorted_bots())
            };
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target,
                llm_routing_calls: 0,
                stale_reasons: profile.stale_reasons.clone(),
                delegated_bots: bots,
            });
        }

        let enabled_bots: Vec<&CrewBotConfig> = profile
            .roster
            .iter()
            .filter(|b| b.enabled && !b.id.eq_ignore_ascii_case("chief"))
            .collect();
        let explicit_target = request
            .target_bot_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if explicit_target.is_some()
            || request.reply_to_task_id.is_some()
            || has_everyone_mention(&request.text)
            || !resolve_mentioned_bots(&request.text, &enabled_bots).is_empty()
        {
            self.scheduler.allow_goal_task(thread_id, None)?;
        }
        // 0. DeterministicFirst: reply_to_task_id (0 LLM calls).
        // Evaluated before `target_bot_id` so drawer replies carrying both `reply_to_task_id` and
        // `target_bot_id` route deterministically to the referenced task; if both are present and
        // the task id is no longer tracked (e.g., after daemon restart), fall through to `target_bot_id`.
        if let Some(reply_task_id) = request
            .reply_to_task_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let task_lookup: Option<(String, bool)> = {
                let threads = self.threads.lock().expect("channel_router mutex poisoned");
                threads.get(thread_id).and_then(|rec| {
                    rec.tasks
                        .iter()
                        .rev()
                        .find(|t| t.task_id == reply_task_id)
                        .map(|t| (t.bot_id.clone(), t.paused))
                })
            };
            if let Some((found_bot_id, is_paused)) = task_lookup {
                if is_continue_command(&request.text)
                    && is_paused
                    && let Some((task_id, bot_id, bots)) = self.resume_paused_task(
                        thread_id,
                        profile,
                        global,
                        recorded_mode,
                        Some(&found_bot_id),
                    )?
                {
                    let state = self.thread_bots(thread_id).state;
                    self.emit(thread_id, state, bots.clone());
                    return Ok(ThreadPostDecision {
                        thread_id: thread_id.to_owned(),
                        state,
                        target: ThreadRouteTarget::Continue { task_id, bot_id },
                        llm_routing_calls: 0,
                        stale_reasons: Vec::new(),
                        delegated_bots: bots,
                    });
                }

                let cfg = enabled_bots
                    .iter()
                    .find(|b| b.id == found_bot_id)
                    .copied()
                    .ok_or_else(|| {
                        CoreError::Invalid(format!(
                            "bot '{found_bot_id}' for task '{reply_task_id}' is disabled or removed"
                        ))
                    })?;

                let (state, bots) = {
                    let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                    let rec = threads.entry(thread_id.to_owned()).or_default();
                    rec.sync_roles_from(profile);
                    self.settle_paused_for_new_dispatch(thread_id, rec, &cfg.id);
                    let snap = self.enqueue_for_bot(
                        thread_id,
                        &profile.project_id,
                        cfg,
                        reply_task_id.to_owned(),
                        &request.text,
                    )?;
                    let summary = summary_from_config(
                        thread_id,
                        cfg,
                        snap.state,
                        snap.active_task_id.or(Some(reply_task_id.to_owned())),
                        snap.queue_depth,
                        rec.bots.get(&cfg.id),
                    );
                    rec.bots.insert(cfg.id.clone(), summary);
                    rec.last_mode = Some(recorded_mode);
                    if is_writer_bot_config(cfg) {
                        rec.begin_builder_work();
                        if let Some(task) =
                            rec.tasks.iter_mut().find(|t| t.task_id == reply_task_id)
                        {
                            task.is_builder_root = true;
                            task.reported = false;
                            task.failed = false;
                        }
                    }
                    let next_state = Self::next_state_for_dispatch(rec, &[cfg]);
                    rec.state = next_state;
                    (next_state, rec.sorted_bots())
                };
                self.emit(thread_id, state, bots.clone());
                return Ok(ThreadPostDecision {
                    thread_id: thread_id.to_owned(),
                    state,
                    target: ThreadRouteTarget::ReplyToTask {
                        task_id: reply_task_id.to_owned(),
                        bot_id: found_bot_id,
                    },
                    llm_routing_calls: 0,
                    stale_reasons: Vec::new(),
                    delegated_bots: bots,
                });
            } else if explicit_target.is_none() {
                return Err(CoreError::NotFound(format!(
                    "task '{reply_task_id}' in thread '{thread_id}'"
                )));
            }
        }

        // 1. DeterministicFirst: explicit target_bot_id (direct drawer reply, 0 LLM calls).
        if let Some(target) = explicit_target {
            let cfg = enabled_bots
                .iter()
                .find(|b| bot_matches_identifier(b, target))
                .copied()
                .ok_or_else(|| {
                    CoreError::Invalid(format!(
                        "bot '{target}' is not enabled or not found in project crew profile"
                    ))
                })?;

            if is_continue_command(&request.text)
                && let Some((task_id, bot_id, bots)) = self.resume_paused_task(
                    thread_id,
                    profile,
                    global,
                    recorded_mode,
                    Some(&cfg.id),
                )?
            {
                let state = self.thread_bots(thread_id).state;
                self.emit(thread_id, state, bots.clone());
                return Ok(ThreadPostDecision {
                    thread_id: thread_id.to_owned(),
                    state,
                    target: ThreadRouteTarget::Continue { task_id, bot_id },
                    llm_routing_calls: 0,
                    stale_reasons: Vec::new(),
                    delegated_bots: bots,
                });
            }

            let (state, _, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &[cfg],
                &request.text,
                Some(recorded_mode),
            )?;
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::DirectBot {
                    bot_id: cfg.id.clone(),
                },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // 2. DeterministicFirst: "continue" / "resume" (0 LLM calls).
        if is_continue_command(&request.text)
            && let Some((task_id, bot_id, bots)) =
                self.resume_paused_task(thread_id, profile, global, recorded_mode, None)?
        {
            let state = self.thread_bots(thread_id).state;
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::Continue { task_id, bot_id },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // 3. DeterministicFirst: @everyone and @Name (single or multiple, including multi-word names, 0 LLM calls).
        if has_everyone_mention(&request.text) {
            if enabled_bots.is_empty() {
                return Err(CoreError::Invalid(
                    "no enabled bots in project crew profile".into(),
                ));
            }
            let (state, bot_ids, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &enabled_bots,
                &request.text,
                Some(recorded_mode),
            )?;
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::Everyone { bot_ids },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        let matched_bots = resolve_mentioned_bots(&request.text, &enabled_bots);
        if !matched_bots.is_empty() {
            let (state, bot_ids, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &matched_bots,
                &request.text,
                Some(recorded_mode),
            )?;
            let target = if bot_ids.len() == 1 {
                ThreadRouteTarget::DirectBot {
                    bot_id: bot_ids.into_iter().next().expect("checked len == 1"),
                }
            } else {
                ThreadRouteTarget::DirectBots { bot_ids }
            };
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target,
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // 4. Non-deterministic prompts: CoSDirect (Chief of Staff decides whether to delegate via crew_delegate).
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.sync_roles_from(profile);
            rec.last_mode = Some(recorded_mode);
            if !rec.is_in_active_engineering_flow() {
                rec.state = ThreadChannelState::CoSDirect;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots.clone());
        Ok(ThreadPostDecision {
            thread_id: thread_id.to_owned(),
            state,
            target: ThreadRouteTarget::CoSDirect,
            llm_routing_calls: 0,
            stale_reasons: Vec::new(),
            delegated_bots: bots,
        })
    }
}
