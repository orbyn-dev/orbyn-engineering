//! `Core` facade methods for Crew global settings, per-project profiles, SetupProber,
//! ThreadChannelService routing, and per-thread delegated bot summaries / SSE subscriptions.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole, CrewGlobalSettings, CrewThreadMode,
    DelegatedBotSummary, EngineModels, EngineStatus, FlowSubagents, ProjectCrewProfile,
    ProjectCrewProfileState, RunState, SetupProbeProposal, Thread, ThreadBotsResponse,
    ThreadChannelEvent, ThreadChannelState, ThreadPostDecision, ThreadPostRequest,
    ThreadRouteTarget,
};
use tokio::sync::broadcast;

use crate::agents::provider_facts::ProviderFacts;
use crate::agents::selection::is_default_model_sentinel;
use crate::app::Core;
use crate::conversation::automations::rfc3339;
use crate::crew::bot_drain::HelperModelOverride;
use crate::crew::channel_router::{bot_matches_identifier, is_continue_command};
use crate::crew::guard::redact;
use crate::crew::profile::{
    ProjectCrewStore, ReviewerSetupError, custom_models_for_engine, resolve_reviewer_bot,
};
use crate::error::{CoreError, Result};
use crate::util::unix_now;

fn require_non_empty_id(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(CoreError::Invalid(format!("{field} must not be empty")));
    }
    Ok(())
}

/// Parses a persisted Crew subagent title (`"Crew @<bot_id>"`) into its non-chief `<bot_id>`.
pub(in crate::crew) fn parse_crew_subagent_bot_id(title: &str) -> Option<String> {
    let trimmed = title.trim();
    let head = trimmed.get(..4)?;
    if !head.eq_ignore_ascii_case("crew") {
        return None;
    }
    let rest = trimmed.get(4..)?;
    let after_crew = rest.trim_start();
    if after_crew.len() == rest.len() {
        return None;
    }
    let raw_id = after_crew.strip_prefix('@')?;
    if raw_id.is_empty()
        || !raw_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        || raw_id.eq_ignore_ascii_case("chief")
    {
        return None;
    }
    Some(raw_id.to_owned())
}

fn canonical_bot_defaults(
    raw_id: &str,
) -> Option<(&'static str, CrewBotRole, BotFaceShape, &'static str)> {
    match raw_id.to_ascii_lowercase().as_str() {
        "build" | "builder" => Some((
            "Builder",
            CrewBotRole::Builder,
            BotFaceShape::Squircle,
            "#4F8EF7",
        )),
        "review" | "reviewer" => Some((
            "Reviewer",
            CrewBotRole::Reviewer,
            BotFaceShape::Hex,
            "#22C55E",
        )),
        "research" | "researcher" => Some((
            "Researcher",
            CrewBotRole::Researcher,
            BotFaceShape::Circle,
            "#0EA5E9",
        )),
        "design" | "designer" => Some((
            "Designer",
            CrewBotRole::Designer,
            BotFaceShape::Circle,
            "#A855F7",
        )),
        "qa" | "test" | "tester" => Some(("QA", CrewBotRole::Tester, BotFaceShape::Hex, "#F59E0B")),
        "arch" | "architect" => Some((
            "Architect",
            CrewBotRole::Architect,
            BotFaceShape::Arch,
            "#8B5CF6",
        )),
        _ => None,
    }
}

fn resolve_persisted_bot_identity(
    raw_id: &str,
    project_roster: &[CrewBotConfig],
    global_roster: &[CrewBotConfig],
) -> (String, String, CrewBotRole, BotFaceShape, String) {
    for roster in [project_roster, global_roster] {
        if let Some(cfg) = roster
            .iter()
            .find(|b| b.id.eq_ignore_ascii_case(raw_id) || b.name.eq_ignore_ascii_case(raw_id))
        {
            let bot_id = if cfg.id.eq_ignore_ascii_case(raw_id) {
                cfg.id.clone()
            } else {
                raw_id.to_owned()
            };
            return (
                bot_id,
                cfg.name.clone(),
                cfg.role,
                cfg.face_shape,
                cfg.face_color.clone(),
            );
        }
    }
    if let Some((default_name, role, default_shape, default_color)) = canonical_bot_defaults(raw_id)
    {
        for roster in [project_roster, global_roster] {
            if let Some(cfg) = roster.iter().find(|b| b.role == role) {
                return (
                    raw_id.to_owned(),
                    cfg.name.clone(),
                    cfg.role,
                    cfg.face_shape,
                    cfg.face_color.clone(),
                );
            }
        }
        return (
            raw_id.to_owned(),
            default_name.to_owned(),
            role,
            default_shape,
            default_color.to_owned(),
        );
    }
    (
        raw_id.to_owned(),
        raw_id.to_owned(),
        CrewBotRole::Custom,
        BotFaceShape::Circle,
        "#64748B".to_owned(),
    )
}

fn is_newer_worker_candidate(candidate: &Thread, existing: &Thread) -> bool {
    let cand_active = candidate.active_run.is_some();
    let cur_active = existing.active_run.is_some();
    if cand_active != cur_active {
        return cand_active;
    }
    if candidate.updated_at != existing.updated_at {
        return candidate.updated_at > existing.updated_at;
    }
    if candidate.created_at != existing.created_at {
        return candidate.created_at > existing.created_at;
    }
    candidate.id > existing.id
}

impl Core {
    fn project_crew_store(&self) -> ProjectCrewStore {
        ProjectCrewStore::new(self.store.clone())
    }

    /// Fetches engine model catalogs and custom model IDs for every available provider in `statuses`.
    pub(crate) async fn crew_models_for_available(
        &self,
        statuses: &[EngineStatus],
    ) -> (HashMap<String, EngineModels>, HashMap<String, Vec<String>>) {
        let mut models = HashMap::new();
        let mut custom = HashMap::new();
        let mut seen = HashSet::new();
        for status in statuses
            .iter()
            .filter(|s| ProviderFacts::of(s).unavailable().is_none())
        {
            if !seen.insert(status.id.clone()) {
                continue;
            }
            if let Ok(catalog) = self.engines.models(&status.id, false).await {
                models.insert(status.id.clone(), catalog);
            }
            custom.insert(
                status.id.clone(),
                custom_models_for_engine(&self.store, &status.id),
            );
        }
        (models, custom)
    }

    /// Fetches engine model catalogs and custom model IDs only for available providers whose
    /// enabled bots configure a non-default explicit model.
    pub(crate) async fn crew_models_for_roster(
        &self,
        roster: &[CrewBotConfig],
        statuses: &[EngineStatus],
    ) -> (HashMap<String, EngineModels>, HashMap<String, Vec<String>>) {
        let mut providers = HashSet::new();
        for bot in roster.iter().filter(|b| b.enabled) {
            let trimmed = bot.model.trim();
            if trimmed.is_empty() || is_default_model_sentinel(trimmed) {
                continue;
            }
            let available = statuses
                .iter()
                .any(|s| s.id == bot.provider && ProviderFacts::of(s).unavailable().is_none());
            if available {
                providers.insert(bot.provider.clone());
            }
        }
        let mut models = HashMap::new();
        let mut custom = HashMap::new();
        for provider in providers {
            if let Ok(catalog) = self.engines.models(&provider, false).await {
                models.insert(provider.clone(), catalog);
            }
            custom.insert(
                provider.clone(),
                custom_models_for_engine(&self.store, &provider),
            );
        }
        (models, custom)
    }

    pub fn crew_global_settings(&self) -> Result<CrewGlobalSettings> {
        self.crew_preview_only()?;
        self.project_crew_store().global_settings()
    }

    pub fn crew_save_global_settings(
        &self,
        settings: &CrewGlobalSettings,
    ) -> Result<CrewGlobalSettings> {
        self.crew_preview_only()?;
        self.project_crew_store()
            .save_global_settings(settings, "person")
    }

    pub async fn crew_project_profile(&self, project_id: &str) -> Result<ProjectCrewProfile> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        self.store.project(project_id)?;
        let statuses = self.engines.statuses(false).await?;
        let crew_store = self.project_crew_store();
        let stored = crew_store.profile(project_id)?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        crew_store.profile_with_staleness_and_models(project_id, &statuses, &models, &custom)
    }

    /// Resolves the enabled `Reviewer` bot for `project_id` as the single source of truth
    /// for pre-PR / independent review, returning a structured `ReviewerSetupError` (never
    /// silently swapping models) if the profile or reviewer provider is unconfigured/stale.
    pub async fn crew_reviewer_bot_for_project(
        &self,
        project_id: &str,
    ) -> Result<std::result::Result<CrewBotConfig, ReviewerSetupError>> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        self.store.project(project_id)?;
        let statuses = self.engines.statuses(false).await?;
        let crew_store = self.project_crew_store();
        let stored = crew_store.profile(project_id)?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let profile = crew_store
            .profile_with_staleness_and_models(project_id, &statuses, &models, &custom)?;
        Ok(resolve_reviewer_bot(&profile, &statuses))
    }

    pub async fn crew_save_project_profile(
        self: &Arc<Self>,
        project_id: &str,
        profile: ProjectCrewProfile,
    ) -> Result<ProjectCrewProfile> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        self.store.project(project_id)?;
        // Always evaluate against live statuses (even when empty) so Ready cannot be confirmed
        // with nonexistent or unavailable providers.
        let statuses = self.engines.statuses(false).await?;
        let (models, custom) = self
            .crew_models_for_roster(&profile.roster, &statuses)
            .await;
        let saved = self.project_crew_store().save_profile_with_models(
            project_id,
            profile,
            Some(&statuses),
            &models,
            &custom,
            "person",
        )?;
        // Region B: transition threads waiting in `SetupGate` out to `Routing` once `Ready`,
        // and kick any persisted/queued bot work for this project.
        if saved.state == ProjectCrewProfileState::Ready {
            self.crew_channels.on_project_profile_ready(project_id);
            if !self
                .crew_bot_drain
                .queued_sessions_for_project(project_id)
                .is_empty()
            {
                self.runs.ensure_crew_bound(self);
                self.kick_channel_drain(project_id.to_owned());
            }
        }
        Ok(saved)
    }

    /// Probes an `Unconfigured` project automatically when `CrewGlobalSettings.auto_setup_new_projects`
    /// is enabled, transitioning `Unconfigured -> Probing -> Proposed` without confirming `Ready`.
    pub async fn crew_auto_probe_if_enabled(
        &self,
        project_id: &str,
    ) -> Result<Option<SetupProbeProposal>> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        let project = self.store.project(project_id)?;
        let crew_store = self.project_crew_store();
        let global = crew_store.global_settings()?;
        if !global.auto_setup_new_projects {
            return Ok(None);
        }
        let stored = crew_store.profile(project_id)?;
        if stored.state != ProjectCrewProfileState::Unconfigured {
            return Ok(None);
        }
        let repo_root = PathBuf::from(&project.path);
        let statuses = self.engines.statuses(false).await?;
        let (models, custom) = self.crew_models_for_available(&statuses).await;
        let proposal = crew_store.probe_and_propose_with_models(
            project_id,
            Some(repo_root.as_path()),
            &statuses,
            &models,
            &custom,
            "system:auto_setup",
        )?;
        Ok(Some(proposal))
    }

    /// Deletes a project's saved Crew profile so it uses the global defaults again.
    /// Returns the unconfigured profile the project now reads through the same path as `GET`.
    pub async fn crew_reset_project_profile(&self, project_id: &str) -> Result<ProjectCrewProfile> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        self.store.project(project_id)?;
        self.store
            .delete_project_crew_profile(project_id, "person")?;
        self.crew_project_profile(project_id).await
    }

    pub async fn crew_probe_project_profile(&self, project_id: &str) -> Result<SetupProbeProposal> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        let project = self.store.project(project_id)?;
        let repo_root = PathBuf::from(&project.path);
        let statuses = self.engines.statuses(false).await?;
        let (models, custom) = self.crew_models_for_available(&statuses).await;
        self.project_crew_store().probe_and_propose_with_models(
            project_id,
            Some(repo_root.as_path()),
            &statuses,
            &models,
            &custom,
            "person",
        )
    }

    pub fn crew_bot_drain(&self) -> &std::sync::Arc<crate::crew::bot_drain::BotDrainScheduler> {
        &self.crew_bot_drain
    }

    fn rosters_for_thread(&self, thread_id: &str) -> (Vec<CrewBotConfig>, Vec<CrewBotConfig>) {
        let crew_store = self.project_crew_store();
        let parent_project_id = self.store.thread(thread_id).ok().map(|t| t.project_id);
        let project_roster = parent_project_id
            .as_deref()
            .and_then(|pid| crew_store.profile(pid).ok())
            .map(|p| p.roster)
            .unwrap_or_default();
        let global_roster = crew_store
            .global_settings()
            .ok()
            .map(|g| g.default_roster)
            .unwrap_or_default();
        (project_roster, global_roster)
    }

    fn persisted_channel_bots(&self, thread_id: &str) -> Vec<DelegatedBotSummary> {
        let Ok(child_ids) = self.store.child_threads(thread_id) else {
            return Vec::new();
        };
        if child_ids.is_empty() {
            return Vec::new();
        }
        let (project_roster, global_roster) = self.rosters_for_thread(thread_id);

        let mut best_by_key: HashMap<String, (String, Thread)> = HashMap::new();
        for child_id in child_ids {
            let Ok(child) = self.store.thread(&child_id) else {
                continue;
            };
            if child
                .lifecycle
                .as_ref()
                .and_then(|l| l.archived_at.as_ref())
                .is_some()
            {
                continue;
            }
            let Some(raw_id) = parse_crew_subagent_bot_id(&child.title) else {
                continue;
            };
            let key = raw_id.to_ascii_lowercase();
            let replace = best_by_key
                .get(&key)
                .is_none_or(|(_, existing)| is_newer_worker_candidate(&child, existing));
            if replace {
                best_by_key.insert(key, (raw_id, child));
            }
        }

        let mut summaries = Vec::with_capacity(best_by_key.len());
        for (_, (raw_id, child)) in best_by_key {
            let (bot_id, bot_name, role, face_shape, face_color) =
                resolve_persisted_bot_identity(&raw_id, &project_roster, &global_roster);
            let latest_run = self.store.latest_run(&child.id).ok().flatten();
            let latest_error = latest_run
                .as_ref()
                .and_then(|r| r.error.as_deref())
                .map(redact)
                .filter(|s| !s.trim().is_empty());

            let (state, status_label, last_error) = match child.active_run.as_ref() {
                Some(run) => match run.state {
                    RunState::AwaitingApproval => (
                        BotSessionState::Paused,
                        "Waiting on approval".to_owned(),
                        None,
                    ),
                    RunState::Admitted => (BotSessionState::Queued, "Queued".to_owned(), None),
                    RunState::Starting => (BotSessionState::Acquiring, "Starting".to_owned(), None),
                    RunState::Running
                    | RunState::Completed
                    | RunState::Failed
                    | RunState::Cancelled
                    | RunState::Interrupted => {
                        (BotSessionState::Executing, "Working".to_owned(), None)
                    }
                },
                None => {
                    let last_state = child
                        .last_run_state
                        .or_else(|| latest_run.as_ref().map(|r| r.state));
                    match last_state {
                        Some(RunState::Completed) => {
                            (BotSessionState::Dormant, "Done".to_owned(), None)
                        }
                        Some(RunState::Failed) => {
                            (BotSessionState::Dormant, "Failed".to_owned(), latest_error)
                        }
                        Some(RunState::Cancelled | RunState::Interrupted) => {
                            (BotSessionState::Dormant, "Stopped".to_owned(), latest_error)
                        }
                        Some(
                            RunState::Admitted
                            | RunState::Starting
                            | RunState::Running
                            | RunState::AwaitingApproval,
                        )
                        | None => (BotSessionState::Dormant, "Idle".to_owned(), None),
                    }
                }
            };

            summaries.push(DelegatedBotSummary {
                thread_id: thread_id.to_owned(),
                bot_id,
                bot_name,
                role,
                face_shape,
                face_color,
                state,
                status_label,
                active_task_id: None,
                queue_depth: 0,
                worker_thread_id: Some(child.id),
                worktree: child.worktree.map(|w| w.branch),
                owned_paths: Vec::new(),
                context_percent: None,
                active_tool_calls: Vec::new(),
                last_error,
                last_summary: None,
                subagents: None,
                helpers: Vec::new(),
            });
        }
        summaries
    }

    fn attach_bot_helpers(&self, thread_id: &str, bots: &mut [DelegatedBotSummary]) -> Result<()> {
        use crate::crew::flow::helpers::{
            ActiveCrewHelper, HELPERS_MAX, NativeSubagentTracker, project_crew_outcomes,
            project_linked_subagents, scrub_display_text,
        };
        use crate::crew::flow::map::reports_subagents;

        if bots.is_empty() {
            return Ok(());
        }
        let (project_roster, global_roster) = self.rosters_for_thread(thread_id);
        let mut engines = Vec::with_capacity(bots.len());
        let mut reported = Vec::with_capacity(bots.len());
        let mut all_worker_ids = Vec::new();
        let mut reported_worker_ids = Vec::new();

        for bot in bots.iter_mut() {
            let engine = bot
                .worker_thread_id
                .as_deref()
                .and_then(|wid| self.store.thread(wid).ok().map(|t| t.engine))
                .or_else(|| {
                    [&project_roster, &global_roster]
                        .into_iter()
                        .flatten()
                        .find(|cfg| {
                            cfg.id.eq_ignore_ascii_case(&bot.bot_id)
                                || cfg.name.eq_ignore_ascii_case(&bot.bot_name)
                        })
                        .map(|cfg| cfg.provider.clone())
                })
                .unwrap_or_default();
            let is_reported = !engine.is_empty()
                && self
                    .engines
                    .engine_tier_and_family(&engine)
                    .is_some_and(|(tier, family)| reports_subagents(tier, &family));
            bot.subagents = Some(if is_reported {
                FlowSubagents::Reported
            } else {
                FlowSubagents::NotReported
            });
            if let Some(wid) = bot.worker_thread_id.as_ref() {
                all_worker_ids.push(wid.clone());
                if is_reported {
                    reported_worker_ids.push(wid.clone());
                }
            }
            engines.push(engine);
            reported.push(is_reported);
        }

        if all_worker_ids.is_empty() {
            for bot in bots.iter_mut() {
                bot.helpers.clear();
            }
            return Ok(());
        }

        let latest_runs = self.store.threads_latest_runs(&all_worker_ids)?;
        let reported_thread_runs: Vec<(String, String)> = reported_worker_ids
            .iter()
            .filter_map(|wid| {
                latest_runs
                    .get(wid)
                    .map(|run_id| (wid.clone(), run_id.clone()))
            })
            .collect();
        let native_events = self
            .store
            .run_subagent_activity_events(&reported_thread_runs)?;
        let subagents_by_parent = self.store.thread_subagents(&reported_worker_ids)?;
        let mut token_threads = Vec::new();
        for sub_rows in subagents_by_parent.values() {
            for sub in sub_rows {
                token_threads.push(sub.thread_id.clone());
            }
        }
        let tokens = self.store.threads_cumulative_tokens(&token_threads)?;
        let crew_outcomes = self.store.thread_crew_helper_outcomes(&all_worker_ids)?;

        struct OwnedActiveHelper {
            task_id: String,
            bot_name: String,
            engine: String,
            state: &'static str,
            caller_run_id: Option<String>,
        }
        let (live_trackers, active_by_caller) = {
            let worker_set: HashSet<&str> = all_worker_ids.iter().map(String::as_str).collect();
            let reg = self
                .crew_channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut trackers = HashMap::new();
            for wid in &reported_worker_ids {
                if let Some(active) = reg.active_by_child.get(wid)
                    && active.reports_subagents
                {
                    trackers.insert(wid.clone(), active.native_subagents.clone());
                }
            }
            let mut by_caller: HashMap<String, Vec<OwnedActiveHelper>> = HashMap::new();
            for run in reg.active_by_child.values() {
                if let Some(caller) = run.caller_thread_id.as_deref()
                    && worker_set.contains(caller)
                {
                    by_caller
                        .entry(caller.to_owned())
                        .or_default()
                        .push(OwnedActiveHelper {
                            task_id: run.task_id.clone(),
                            bot_name: run.bot_name.clone(),
                            engine: run.engine.clone(),
                            state: if run.waiting_approval {
                                "waiting_approval"
                            } else {
                                "running"
                            },
                            caller_run_id: run.batch_run_id.clone(),
                        });
                }
            }
            (trackers, by_caller)
        };

        let person = self.display_redactor()?;
        let scrub_title = |raw: &str| scrub_display_text(Some(&person), raw, 160);
        let scrub_engine = |raw: &str| scrub_display_text(Some(&person), raw, 60);

        for (idx, bot) in bots.iter_mut().enumerate() {
            let Some(wid) = bot.worker_thread_id.as_deref() else {
                bot.helpers.clear();
                continue;
            };
            let latest_run_id = latest_runs.get(wid).map(String::as_str);
            let mut seen_ids = BTreeSet::new();
            let mut combined = Vec::new();
            let engine = &engines[idx];

            if reported[idx] {
                let tracker = if let Some(raw_events) = native_events.get(wid)
                    && !raw_events.is_empty()
                {
                    let mut parsed = NativeSubagentTracker::default();
                    for raw in raw_events {
                        parsed.observe_json(raw);
                    }
                    parsed
                } else {
                    live_trackers.get(wid).cloned().unwrap_or_default()
                };
                seen_ids.extend(tracker.agent_thread_ids().map(str::to_owned));
                combined.extend(tracker.to_rows(engine, &scrub_title, &scrub_engine));
            }

            let active_refs: Vec<ActiveCrewHelper<'_>> = active_by_caller
                .get(wid)
                .map(|list| {
                    list.iter()
                        .map(|h| ActiveCrewHelper {
                            task_id: &h.task_id,
                            bot_name: &h.bot_name,
                            engine: &h.engine,
                            state: h.state,
                            caller_run_id: h.caller_run_id.as_deref(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let persisted_outcomes = crew_outcomes.get(wid).map(Vec::as_slice).unwrap_or(&[]);
            if !persisted_outcomes.is_empty() || !active_refs.is_empty() {
                combined.extend(project_crew_outcomes(
                    persisted_outcomes,
                    &active_refs,
                    latest_run_id,
                    &mut seen_ids,
                    &scrub_title,
                    &scrub_engine,
                    engine,
                ));
            }

            if reported[idx]
                && let Some(sub_rows) = subagents_by_parent.get(wid)
            {
                combined.extend(project_linked_subagents(
                    sub_rows,
                    latest_run_id,
                    &tokens,
                    &mut seen_ids,
                    &scrub_title,
                    &scrub_engine,
                    &|title| parse_crew_subagent_bot_id(title).is_some(),
                ));
            }

            combined.truncate(HELPERS_MAX);
            bot.helpers = combined;
        }
        Ok(())
    }

    pub fn crew_thread_bots(&self, thread_id: &str) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        let persisted = self.persisted_channel_bots(thread_id);
        let mut snapshot = self
            .crew_channels
            .merge_persisted_bots(thread_id, persisted);
        self.attach_bot_helpers(thread_id, &mut snapshot.bots)?;
        snapshot.goal = self.crew_goal_snapshot(thread_id)?;
        Ok(snapshot)
    }

    pub fn crew_thread_channel_snapshot(&self, thread_id: &str) -> Result<ThreadChannelEvent> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        let current = self.crew_thread_bots(thread_id)?;
        Ok(ThreadChannelEvent {
            thread_id: current.thread_id,
            state: current.state,
            bots: current.bots,
            timestamp: rfc3339(unix_now()).unwrap_or_default(),
        })
    }

    pub fn crew_subscribe_thread_channel(&self) -> Result<broadcast::Receiver<ThreadChannelEvent>> {
        self.crew_preview_only()?;
        Ok(self.crew_channels.subscribe())
    }

    /// Only the person transport can pause, resume or stop a goal. A pause holds the
    /// next wave, allowing already claimed workers to finish and retain their evidence.
    pub async fn crew_control_goal(
        self: &Arc<Self>,
        thread_id: &str,
        goal_id: &str,
        action: &str,
    ) -> Result<orbyn_contracts::CrewGoal> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("goal_id", goal_id)?;
        if !matches!(action, "pause" | "resume" | "stop") {
            return Err(CoreError::Invalid("Choose pause, resume or stop.".into()));
        }
        let thread = self.store.thread(thread_id)?;
        if action == "resume"
            && (!self.goal_lead_allowed(&thread)
                || !self.store.project(&thread.project_id)?.trusted)
        {
            return Err(CoreError::Invalid(
                "Resume requires a trusted Team project with Full Autopilot.".into(),
            ));
        }
        let goal = self
            .store
            .control_crew_goal(thread_id, goal_id, action, None)?;
        self.crew_channels.notify_goal(thread_id);
        match action {
            "stop" => {
                let channel_stop = self.stop_goal_workers(&thread, &goal);
                self.cancel_goal_verification(thread_id, &goal).await?;
                channel_stop?;
            }
            "resume" => {
                self.runs.ensure_crew_bound(self);
                self.note_crew_human_message(thread_id);
                self.kick_channel_drain(thread.project_id);
                if let Err(err) = self.enqueue_for_lead(
                    thread_id, &format!("<crew-goal-wake id=\"{goal_id}\"/>\nThe person resumed this Crew goal. Read crew_delegate(action=\"status\") and continue from its current evidence without repeating completed or active work.")
                ) {
                    self.store.control_crew_goal(thread_id, goal_id, "pause", None)?;
                    self.crew_channels.notify_goal(thread_id);
                    return Err(err);
                }
            }
            _ => {}
        }
        Ok(goal)
    }

    pub fn crew_stop_thread_bot(
        self: &Arc<Self>,
        thread_id: &str,
        bot_id: &str,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("bot_id", bot_id)?;
        self.stop_channel_bot(thread_id, bot_id)?;
        self.crew_thread_bots(thread_id)
    }

    pub fn crew_stop_all_thread_bots(
        self: &Arc<Self>,
        thread_id: &str,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        self.stop_all_channel_bots(thread_id)?;
        self.crew_thread_bots(thread_id)
    }

    /// Retries or reassigns the most recently failed task on `(thread_id, failed_bot_id)`
    /// (`Failed -> Running`) and kicks the project's channel drain.
    pub async fn crew_retry_failed_bot_task(
        self: &Arc<Self>,
        thread_id: &str,
        project_id: &str,
        failed_bot_id: &str,
        target_bot_id: Option<&str>,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("project_id", project_id)?;
        require_non_empty_id("failed_bot_id", failed_bot_id)?;
        if let Some(task_id) = self.crew_bot_drain.failed_task_id(thread_id, failed_bot_id)
            && self
                .store
                .crew_goal(thread_id)?
                .is_some_and(|g| g.attempts.iter().any(|a| a.task_id == task_id))
        {
            return Err(CoreError::Invalid("Retry this goal step through the lead to keep its dependencies and attempt budget.".into()));
        }
        self.store.project(project_id)?;
        let statuses = self.engines.statuses(false).await?;
        let crew_store = self.project_crew_store();
        let stored = crew_store.profile(project_id)?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let profile = crew_store
            .profile_with_staleness_and_models(project_id, &statuses, &models, &custom)?;
        if profile.state != ProjectCrewProfileState::Ready {
            return Err(CoreError::Invalid(format!(
                "Project Crew profile is {:?}; cannot retry failed task until Ready",
                profile.state
            )));
        }
        let target_needle = target_bot_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(failed_bot_id);
        let target_bot = profile
            .roster
            .iter()
            .find(|b| b.enabled && bot_matches_identifier(b, target_needle))
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "bot '{target_needle}' is not enabled or not found in project crew profile"
                ))
            })?;
        self.runs.ensure_crew_bound(self);
        self.crew_channels.retry_or_reassign_failed_task(
            thread_id,
            failed_bot_id,
            target_bot,
            &profile,
            override_cfg,
        )?;
        self.kick_channel_drain(project_id.to_owned());
        Ok(self.crew_channels.thread_bots(thread_id))
    }

    pub async fn crew_post_thread_channel(
        self: &Arc<Self>,
        thread_id: &str,
        request: &ThreadPostRequest,
    ) -> Result<ThreadPostDecision> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("project_id", &request.project_id)?;
        let project = self.store.project(&request.project_id)?;
        self.runs.ensure_crew_bound(self);
        let persisted = self.persisted_channel_bots(thread_id);
        self.crew_channels
            .merge_persisted_bots(thread_id, persisted);
        let global = self.project_crew_store().global_settings()?;
        let statuses = self.engines.statuses(false).await?;
        let crew_store = self.project_crew_store();
        let stored = crew_store.profile(&request.project_id)?;
        let (models, custom) = self.crew_models_for_roster(&stored.roster, &statuses).await;
        let mut profile = crew_store.profile_with_staleness_and_models(
            &request.project_id,
            &statuses,
            &models,
            &custom,
        )?;
        let effective_mode = request
            .mode
            .or(profile.default_thread_mode)
            .unwrap_or(global.default_thread_mode);

        // Wire `CrewGlobalSettings.auto_setup_new_projects`: automatically run SetupProber on an
        // unconfigured project in Team mode so a Proposed profile is ready for human confirmation,
        // while keeping SetupGate closed until the person confirms Ready.
        if effective_mode == CrewThreadMode::Team
            && !request.run_solo_once
            && profile.state == ProjectCrewProfileState::Unconfigured
            && global.auto_setup_new_projects
        {
            let repo_root = PathBuf::from(&project.path);
            let (avail_models, avail_custom) = self.crew_models_for_available(&statuses).await;
            if let Ok(proposal) = crew_store.probe_and_propose_with_models(
                &request.project_id,
                Some(repo_root.as_path()),
                &statuses,
                &avail_models,
                &avail_custom,
                "system:auto_setup",
            ) {
                profile = proposal.profile;
            }
        }

        if let Some(target) = request
            .target_bot_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !request.text.trim().is_empty()
            && !request.run_solo_once
            && effective_mode == CrewThreadMode::Team
            && profile.state == ProjectCrewProfileState::Ready
            && !is_continue_command(&request.text)
            && profile.roster.iter().any(|b| {
                b.enabled
                    && !b.id.eq_ignore_ascii_case("chief")
                    && bot_matches_identifier(b, target)
            })
            && let Some(bot_id) = self.try_steer_channel_bot(thread_id, target, &request.text)?
        {
            let current = self.crew_channels.thread_bots(thread_id);
            let route_target = match request
                .reply_to_task_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(task_id) => ThreadRouteTarget::ReplyToTask {
                    task_id: task_id.to_owned(),
                    bot_id,
                },
                None => ThreadRouteTarget::DirectBot { bot_id },
            };
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: current.state,
                target: route_target,
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: current.bots,
            });
        }
        let decision = self
            .crew_channels
            .post(thread_id, request, &profile, &global)?;
        let recorded_mode = if request.run_solo_once {
            CrewThreadMode::Solo
        } else {
            effective_mode
        };
        if let Err(error) = self.store.set_crew_thread_mode(thread_id, recorded_mode) {
            tracing::warn!(%error, "could not persist the Crew thread mode");
        }
        if matches!(
            decision.state,
            ThreadChannelState::Dispatched
                | ThreadChannelState::Reviewing
                | ThreadChannelState::Verifying
        ) && !matches!(
            decision.target,
            ThreadRouteTarget::CoSDirect | ThreadRouteTarget::SetupGate
        ) {
            self.kick_channel_drain(request.project_id.clone());
        }
        Ok(decision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::store::{Admission, NewProject, NewThread};
    use crate::testing::TempDir;
    use orbyn_contracts::BotEffort;

    fn test_core(dir: &std::path::Path) -> Arc<Core> {
        let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        Arc::new(Core::open(config).unwrap())
    }

    fn create_child(
        core: &Core,
        project_id: &str,
        cwd: &str,
        parent_id: &str,
        title: &str,
        relation: &str,
    ) -> Thread {
        core.store
            .create_thread(NewThread {
                project_id: project_id.to_owned(),
                title: title.to_owned(),
                engine: "alpha".to_owned(),
                model: None,
                cwd: cwd.to_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(parent_id.to_owned()),
                relation: Some(relation.to_owned()),
                scratch: false,
            })
            .unwrap()
    }

    #[test]
    fn parses_crew_subagent_bot_ids_and_rejects_chief_or_non_crew() {
        assert_eq!(
            parse_crew_subagent_bot_id("Crew @build").as_deref(),
            Some("build")
        );
        assert_eq!(
            parse_crew_subagent_bot_id("  crew  @review-2 ").as_deref(),
            Some("review-2")
        );
        assert_eq!(parse_crew_subagent_bot_id("Crew @chief"), None);
        assert_eq!(parse_crew_subagent_bot_id("Crew @Chief"), None);
        assert_eq!(parse_crew_subagent_bot_id("Crew@build"), None);
        assert_eq!(parse_crew_subagent_bot_id("Subagent worker"), None);
        assert_eq!(parse_crew_subagent_bot_id("🔥 emoji"), None);
    }

    #[test]
    fn reconciles_persisted_subagent_bots_across_restart_with_names_worker_ids_and_statuses() {
        let dir = TempDir::new();
        let project_dir = dir.path().join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.to_string_lossy().into_owned();

        let (parent_id, build_new_id, review_id, research_id, secops_id) = {
            let core = test_core(dir.path());
            let project = core
                .store
                .add_project(NewProject {
                    path: &project_path,
                    name: "project",
                    is_git: false,
                    managed: false,
                    scratch: false,
                })
                .unwrap();
            core.store.trust_project(&project.id, "test").unwrap();

            // Save a global default roster naming custom bot `@secops` -> `SecOps`.
            let mut global = CrewGlobalSettings::default();
            global.default_roster.push(CrewBotConfig {
                id: "secops".to_owned(),
                name: "SecOps".to_owned(),
                role: CrewBotRole::Custom,
                face_shape: BotFaceShape::Arch,
                face_color: "#EF4444".to_owned(),
                provider: "claude".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::Default,
                worktree_isolated: false,
                enabled: true,
            });
            core.crew_save_global_settings(&global).unwrap();

            let parent = core
                .store
                .create_thread(NewThread {
                    project_id: project.id.clone(),
                    title: "Lead thread".into(),
                    engine: "alpha".into(),
                    model: None,
                    cwd: project_path.clone(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: None,
                    relation: None,
                    scratch: false,
                })
                .unwrap();

            // Superseded older Crew @build child thread + newer completed Crew @build child thread.
            let build_old = create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Crew @build",
                "subagent",
            );
            let old_run = core
                .store
                .admit_run(Admission {
                    thread_id: &build_old.id,
                    prompt: "old",
                    actor: "crew",
                })
                .unwrap();
            core.store
                .finish_run(&old_run.id, RunState::Failed, Some("stale fail"))
                .unwrap();

            let build_new = create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Crew @build",
                "subagent",
            );
            let build_run = core
                .store
                .admit_run(Admission {
                    thread_id: &build_new.id,
                    prompt: "build",
                    actor: "crew",
                })
                .unwrap();
            core.store
                .finish_run(&build_run.id, RunState::Completed, None)
                .unwrap();

            // Failed Crew @review child thread.
            let review = create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Crew @review",
                "subagent",
            );
            let review_run = core
                .store
                .admit_run(Admission {
                    thread_id: &review.id,
                    prompt: "review",
                    actor: "crew",
                })
                .unwrap();
            core.store
                .finish_run(&review_run.id, RunState::Failed, Some("provider offline"))
                .unwrap();

            // Never-ran Crew @research child thread -> Idle.
            let research = create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Crew @research",
                "subagent",
            );

            // Custom Crew @secops child thread -> Stopped on cancelled run.
            let secops = create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Crew @secops",
                "subagent",
            );
            let secops_run = core
                .store
                .admit_run(Admission {
                    thread_id: &secops.id,
                    prompt: "audit",
                    actor: "crew",
                })
                .unwrap();
            core.store
                .finish_run(&secops_run.id, RunState::Cancelled, None)
                .unwrap();

            // Non-Crew subagent and Crew @chief must not be reconciled as delegated bots.
            create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Crew @chief",
                "subagent",
            );
            create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Plain subagent",
                "subagent",
            );
            create_child(
                &core,
                &project.id,
                &project_path,
                &parent.id,
                "Crew @forked",
                "fork",
            );

            (parent.id, build_new.id, review.id, research.id, secops.id)
        };

        // Re-open a fresh Core (simulating daemon restart with empty in-memory ThreadChannelService).
        let restarted = test_core(dir.path());
        assert!(
            restarted
                .crew_channels
                .thread_bots(&parent_id)
                .bots
                .is_empty()
        );

        let resp = restarted.crew_thread_bots(&parent_id).unwrap();
        let ids: Vec<&str> = resp.bots.iter().map(|b| b.bot_id.as_str()).collect();
        assert_eq!(ids, vec!["build", "research", "review", "secops"]);

        let build = resp.bots.iter().find(|b| b.bot_id == "build").unwrap();
        assert_eq!(build.bot_name, "Builder");
        assert_eq!(build.role, CrewBotRole::Builder);
        assert_eq!(build.state, BotSessionState::Dormant);
        assert_eq!(build.status_label, "Done");
        assert_eq!(
            build.worker_thread_id.as_deref(),
            Some(build_new_id.as_str())
        );
        assert_eq!(build.last_error, None);

        let review = resp.bots.iter().find(|b| b.bot_id == "review").unwrap();
        assert_eq!(review.bot_name, "Reviewer");
        assert_eq!(review.role, CrewBotRole::Reviewer);
        assert_eq!(review.state, BotSessionState::Dormant);
        assert_eq!(review.status_label, "Failed");
        assert_eq!(review.worker_thread_id.as_deref(), Some(review_id.as_str()));
        assert_eq!(review.last_error.as_deref(), Some("provider offline"));

        let research = resp.bots.iter().find(|b| b.bot_id == "research").unwrap();
        assert_eq!(research.bot_name, "Researcher");
        assert_eq!(research.role, CrewBotRole::Researcher);
        assert_eq!(research.state, BotSessionState::Dormant);
        assert_eq!(research.status_label, "Idle");
        assert_eq!(
            research.worker_thread_id.as_deref(),
            Some(research_id.as_str())
        );

        let secops = resp.bots.iter().find(|b| b.bot_id == "secops").unwrap();
        assert_eq!(secops.bot_name, "SecOps");
        assert_eq!(secops.role, CrewBotRole::Custom);
        assert_eq!(secops.status_label, "Stopped");
        assert_eq!(secops.worker_thread_id.as_deref(), Some(secops_id.as_str()));

        // SSE initial snapshot returns the exact same reconciled bots.
        let snapshot = restarted.crew_thread_channel_snapshot(&parent_id).unwrap();
        assert_eq!(snapshot.bots, resp.bots);
    }
}
