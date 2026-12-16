mod launch;
mod outcome;

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{CREW_MAX_DEPTH, EngineStatus, ProjectCrewProfileState, Thread, Worktree};

use super::{parallel, unavailable_reason};
use crate::agents::driver::EngineDriver;
use crate::agents::provider_facts::ProviderFacts;
use crate::app::Core;
use crate::crew::profile::{
    ProjectCrewStore, ResolvedBotModel, custom_models_for_engine, resolve_bot_model,
};
use crate::crew::worktree::resolve_nested_target_repo;
use launch::AcquiredBotLaunch;
use outcome::TurnBudgetPause;

impl Core {
    /// Spawns a background drain pass for `project_id`.
    pub(crate) fn kick_channel_drain(self: &Arc<Self>, project_id: String) {
        let core = Arc::clone(self);
        tokio::spawn(async move {
            core.drain_project_queues(&project_id).await;
        });
    }

    /// Test-support helper that enqueues one channel bot delegation onto `thread_id`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn dispatch_bot_delegation_for_test(
        self: &Arc<Self>,
        thread_id: &str,
        profile: &orbyn_contracts::ProjectCrewProfile,
        bot: &orbyn_contracts::CrewBotConfig,
        prompt: &str,
    ) -> crate::error::Result<String> {
        self.runs.ensure_crew_bound(self);
        let (task_id, _, _) = self.crew.channels.dispatch_bot_delegation(
            thread_id,
            profile,
            bot,
            prompt,
            Vec::new(),
            0,
        )?;
        Ok(task_id)
    }

    /// Test-support helper that drains queued channel bot sessions for `project_id`.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn drain_project_queues_for_test(self: &Arc<Self>, project_id: &str) {
        self.drain_project_queues(project_id).await;
    }

    /// Serialises and drains queued channel bot sessions for `project_id`, enforcing
    /// `max_parallel_bots`, `StrictDepthOne`, `NoSilentModelSwap`, `SingleWriteLease`, and
    /// `never_asks` non-interactive execution.
    pub(crate) async fn drain_project_queues(self: &Arc<Self>, project_id: &str) {
        let _guard = self.crew.drain_lock.lock().await;
        let candidates = self.crew.bot_drain.queued_sessions_for_project(project_id);
        if candidates.is_empty() {
            return;
        }
        let statuses = self.engines.statuses(false).await.unwrap_or_default();
        let crew_store = ProjectCrewStore::new(self.store.clone());
        let Ok(stored) = crew_store.profile(project_id) else {
            return;
        };
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let Ok(profile) =
            crew_store.profile_with_staleness_and_models(project_id, &statuses, &models, &custom)
        else {
            return;
        };
        let global_roster = crew_store
            .global_settings()
            .map(|settings| settings.default_roster)
            .unwrap_or_default();

        // Region A / NoSilentModelSwap gate: never execute queued bots on a non-Ready (Stale,
        // Unconfigured, Probing, or Proposed) profile. Fail queued items cleanly with explicit
        // stale reasons so nothing launches on a broken provider or hangs silently.
        if profile.state != ProjectCrewProfileState::Ready {
            self.fail_stale_profile(project_id, &profile, candidates);
            return;
        }

        for (thread_id, bot_id) in candidates {
            let acq_snap = match self.crew.bot_drain.try_acquire(
                &thread_id,
                &bot_id,
                profile.max_parallel_bots,
            ) {
                Ok(snap) => snap,
                Err(err) => {
                    if err.to_string().contains("max_parallel_bots capacity") {
                        break;
                    }
                    continue;
                }
            };
            self.crew
                .channels
                .sync_bot_acquiring(&thread_id, &bot_id, &acq_snap);

            let Some(item) = self.crew.bot_drain.peek_active_item(&thread_id, &bot_id) else {
                self.fail_acquiring(
                    &thread_id,
                    project_id,
                    &bot_id,
                    "unknown",
                    None,
                    "missing active queue item",
                );
                continue;
            };
            if item.depth > CREW_MAX_DEPTH {
                self.fail_acquiring(
                    &thread_id,
                    project_id,
                    &bot_id,
                    &item.task_id,
                    None,
                    &format!(
                        "StrictDepthOne: depth {} exceeds max_depth {CREW_MAX_DEPTH}",
                        item.depth
                    ),
                );
                continue;
            }

            let resolved = parallel::queued_config_with_global(&profile, &global_roster, &item);
            let Some(bot_cfg) = resolved.as_ref() else {
                self.fail_acquiring(
                    &thread_id,
                    project_id,
                    &bot_id,
                    &item.task_id,
                    None,
                    &format!(
                        "NoSilentModelSwap: bot '{bot_id}' is disabled or not configured in project crew profile"
                    ),
                );
                continue;
            };

            // W2: the saved selection is authoritative for model and effort. A legacy label
            // migrates in the resolver; an ambiguous label holds the run here instead of guessing
            // a model, and the legacy fields stay only as the resolver's fallback. A queue item
            // carrying its own provider/model/effort override (for example an inherited sub-worker
            // configuration) resolves as that override and never falls back to the profile bot's
            // default when the override has no valid selection.
            let mut effective_bot = bot_cfg.clone();
            if let Some(provider) = item
                .provider
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty() && *value != bot_cfg.provider)
            {
                effective_bot.provider = provider.to_owned();
            }
            if let Some(model) = item
                .model
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty() && *value != bot_cfg.model)
            {
                effective_bot.model = model.to_owned();
            }
            if let Some(effort) = item.effort
                && effort != bot_cfg.effort
            {
                effective_bot.effort = effort;
            }
            let selection = match self
                .resolve_crew_bot_selection(Some(project_id), &effective_bot)
                .await
            {
                Ok(selection) if selection.ambiguous => {
                    let saved = selection
                        .record
                        .legacy_original
                        .as_deref()
                        .unwrap_or("effort");
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &format!(
                            "Choose a model for '{}' before sending: saved Effort '{}' has no unique match offered by '{}'.",
                            bot_cfg.name, saved, bot_cfg.provider
                        ),
                    );
                    continue;
                }
                Ok(selection) => selection,
                Err(err) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &format!(
                            "Could not resolve the saved model for '{}': {}",
                            bot_cfg.name,
                            err.public_message()
                        ),
                    );
                    continue;
                }
            };
            let provider = {
                let selected = selection.record.provider.trim();
                if selected.is_empty() {
                    item.provider
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&bot_cfg.provider)
                } else {
                    selected
                }
            };
            let driver = match self.check_bot_provider_available(&bot_cfg.name, provider, &statuses)
            {
                Ok(driver) => driver,
                Err(reason) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &reason,
                    );
                    continue;
                }
            };

            // The resolver has already mapped the stored selection to an explicit model id or
            // the engine default; only an explicit id is checked against the live catalog, so a
            // stale record still fails instead of silently swapping models.
            let resolved_model = match selection.model.clone() {
                None => None,
                Some(raw_model) => {
                    let catalog = self.engines.models(provider, false).await.ok();
                    let custom_models = custom_models_for_engine(&self.store, provider);
                    match resolve_bot_model(&raw_model, catalog.as_ref(), &custom_models) {
                        ResolvedBotModel::Default => None,
                        ResolvedBotModel::ExactId(s) | ResolvedBotModel::MatchedLabel(s) => Some(s),
                        ResolvedBotModel::Unrecognized { configured } => {
                            self.fail_acquiring(
                                &thread_id,
                                project_id,
                                &bot_id,
                                &item.task_id,
                                Some(bot_cfg),
                                &format!(
                                    "NoSilentModelSwap: bot '{}' model '{}' is not offered by provider '{}'",
                                    bot_cfg.name, configured, provider
                                ),
                            );
                            continue;
                        }
                    }
                }
            };
            let selection_effort = selection.effort.clone();
            let selection_options = selection.record.options.clone();

            let parent_thread = match self.store.thread(&thread_id) {
                Ok(t) => t,
                Err(err) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &format!("parent thread unavailable: {}", err.public_message()),
                    );
                    continue;
                }
            };
            let isolated_dispatch = parallel::requires_isolation(&item.task_id);
            match self.store.project(project_id) {
                Ok(project) if project.trusted => {
                    if isolated_dispatch
                        && (!self.config.crew_writer_worktrees
                            || self.ready_team_profile_for_thread(&parent_thread).is_none()
                            || resolve_nested_target_repo(
                                Path::new(&project.path),
                                &item.owned_paths,
                            )
                            .is_some())
                    {
                        self.fail_acquiring(
                            &thread_id,
                            project_id,
                            &bot_id,
                            &item.task_id,
                            Some(bot_cfg),
                            "Parallel Builders require isolated worktrees in the current Team project.",
                        );
                        continue;
                    }
                }
                Ok(_) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        "project folder is not trusted",
                    );
                    continue;
                }
                Err(err) => {
                    self.fail_acquiring(
                        &thread_id,
                        project_id,
                        &bot_id,
                        &item.task_id,
                        Some(bot_cfg),
                        &format!("project unavailable: {}", err.public_message()),
                    );
                    continue;
                }
            }

            let (target_repo, caller_thread_id) = {
                let reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (
                    reg.task_target_repo.get(&item.task_id).cloned(),
                    reg.helper_caller_by_task.get(&item.task_id).cloned(),
                )
            };

            let mut worktree_path = item.worktree_path.clone();
            let mut bot_worktree: Option<Worktree> = None;
            let mut target_checkout: Option<String> = None;
            let mut effective_owned_paths = item.owned_paths.clone();
            if bot_cfg.worktree_isolated && self.config.crew_writer_worktrees {
                match self
                    .crew_bot_worktree(
                        project_id,
                        &thread_id,
                        &bot_cfg.id,
                        &item.owned_paths,
                        target_repo.as_deref(),
                    )
                    .await
                {
                    Ok(Some((wt, scoped_paths))) => {
                        // Git may already have the bot branch checked out in the lead's folder.
                        if isolated_dispatch
                            && !std::fs::canonicalize(&wt.path)
                                .and_then(|worker| {
                                    std::fs::canonicalize(&parent_thread.cwd)
                                        .map(|lead| !lead.starts_with(worker))
                                })
                                .unwrap_or(false)
                        {
                            self.fail_acquiring(
                                &thread_id,
                                project_id,
                                &bot_id,
                                &item.task_id,
                                Some(bot_cfg),
                                "A parallel Builder must run outside the lead's checkout.",
                            );
                            continue;
                        }
                        if let Err(err) = self.crew.bot_drain.set_active_worktree(
                            &thread_id,
                            &bot_id,
                            Some(wt.path.clone()),
                        ) {
                            self.fail_acquiring(
                                &thread_id,
                                project_id,
                                &bot_id,
                                &item.task_id,
                                Some(bot_cfg),
                                &err.public_message(),
                            );
                            continue;
                        }
                        worktree_path = Some(wt.path.clone());
                        bot_worktree = Some(wt);
                        effective_owned_paths = scoped_paths;
                    }
                    Ok(None) if isolated_dispatch => {
                        self.fail_acquiring(
                            &thread_id,
                            project_id,
                            &bot_id,
                            &item.task_id,
                            Some(bot_cfg),
                            "Could not isolate this parallel Builder in a Git worktree.",
                        );
                        continue;
                    }
                    Ok(None) => {}
                    Err(msg) => {
                        self.fail_acquiring(
                            &thread_id,
                            project_id,
                            &bot_id,
                            &item.task_id,
                            Some(bot_cfg),
                            &msg,
                        );
                        continue;
                    }
                }
            } else if let Some(ref explicit_repo) = target_repo {
                match self
                    .resolve_verified_nested_target_repo(
                        project_id,
                        explicit_repo,
                        &item.owned_paths,
                    )
                    .await
                {
                    Ok((nested, scoped_paths)) => {
                        target_checkout = Some(nested.to_string_lossy().into_owned());
                        effective_owned_paths = scoped_paths;
                    }
                    Err(msg) => {
                        self.fail_acquiring(
                            &thread_id,
                            project_id,
                            &bot_id,
                            &item.task_id,
                            Some(bot_cfg),
                            &msg,
                        );
                        continue;
                    }
                }
            }

            // Region C: enforce per-task `turn_budget` (`TurnBudgetHit -> Stopped/Paused`).
            let prior_turns = self
                .crew
                .channels
                .task_turns_used(&thread_id, &item.task_id);
            if profile.turn_budget > 0 && prior_turns >= profile.turn_budget {
                self.pause_turn_budget_exceeded(TurnBudgetPause {
                    thread_id: &thread_id,
                    project_id,
                    bot_id: &bot_id,
                    bot_cfg,
                    item: &item,
                    caller_thread_id: caller_thread_id.as_deref(),
                    worktree_path: worktree_path.as_deref(),
                    turn_budget: profile.turn_budget,
                });
                continue;
            }

            self.launch_acquired_bot(AcquiredBotLaunch {
                project_id,
                thread_id: &thread_id,
                bot_id: &bot_id,
                profile: &profile,
                item: &item,
                bot_cfg,
                provider,
                driver: &driver,
                resolved_model,
                effort: selection_effort,
                options: selection_options,
                parent_thread: &parent_thread,
                caller_thread_id,
                worktree_path,
                bot_worktree,
                target_checkout,
                effective_owned_paths,
            })
            .await;
        }
    }

    pub(super) fn check_bot_provider_available(
        &self,
        bot_name: &str,
        provider: &str,
        statuses: &[EngineStatus],
    ) -> std::result::Result<Arc<dyn EngineDriver>, String> {
        let Some(status) = statuses.iter().find(|s| s.id == provider) else {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is not installed or was removed"
            ));
        };
        if let Some(unavail) = ProviderFacts::of(status).unavailable() {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is unavailable ({})",
                unavailable_reason(&unavail)
            ));
        }
        if let Err(err) = self.engines.check_enabled(provider) {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is disabled ({})",
                err.public_message()
            ));
        }
        self.engines.driver(provider).map_err(|err| {
            format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' driver unavailable ({})",
                err.public_message()
            )
        })
    }

    pub(super) fn find_reusable_child_thread(
        &self,
        parent_thread_id: &str,
        bot_id: &str,
        expected_engine: &str,
        expected_cwd: &str,
    ) -> Option<Thread> {
        let key = (parent_thread_id.to_owned(), bot_id.to_owned());
        let cached_id = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.persistent_child.get(&key).cloned()
        };

        let mut candidate_ids: Vec<String> = Vec::new();
        if let Some(id) = cached_id {
            candidate_ids.push(id);
        }
        // Rehydrate persistent child thread bindings from SQLite after daemon restarts so follow-up
        // delegations reuse the existing `Crew @<bot_id>` subagent thread instead of spawning duplicates.
        if let Ok(stored_ids) = self.store.find_crew_child_threads(parent_thread_id, bot_id) {
            for id in stored_ids {
                if !candidate_ids.contains(&id) {
                    candidate_ids.push(id);
                }
            }
        }

        for candidate_id in candidate_ids {
            {
                let reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if reg.active_by_child.contains_key(&candidate_id) {
                    continue;
                }
            }
            let Ok(thread) = self.store.thread(&candidate_id) else {
                continue;
            };
            let archived = thread
                .lifecycle
                .as_ref()
                .and_then(|l| l.archived_at.as_ref())
                .is_some();
            if !archived
                && thread.engine == expected_engine
                && thread.cwd == expected_cwd
                && thread.active_run.is_none()
            {
                let mut reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.persistent_child.insert(key, thread.id.clone());
                return Some(thread);
            }
        }
        None
    }
}
