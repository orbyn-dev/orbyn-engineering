//! `Core` facade methods for Crew global settings, per-project profiles, SetupProber,
//! ThreadChannelService routing, and per-thread delegated bot summaries / SSE subscriptions.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    CrewBotConfig, CrewGlobalSettings, CrewThreadMode, EngineModels, EngineStatus,
    ProjectCrewProfile, ProjectCrewProfileState, SetupProbeProposal, ThreadBotsResponse,
    ThreadChannelEvent, ThreadChannelState, ThreadPostDecision, ThreadPostRequest,
    ThreadRouteTarget,
};
use tokio::sync::broadcast;

use crate::agents::provider_facts::ProviderFacts;
use crate::agents::selection::is_default_model_sentinel;
use crate::app::Core;
use crate::crew::bot_drain::HelperModelOverride;
use crate::crew::channel_router::{bot_matches_identifier, is_continue_command};
use crate::crew::profile::{
    ProjectCrewStore, ReviewerSetupError, custom_models_for_engine, resolve_reviewer_bot,
};
use crate::error::{CoreError, Result};

fn require_non_empty_id(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(CoreError::Invalid(format!("{field} must not be empty")));
    }
    Ok(())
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

    pub fn crew_thread_bots(&self, thread_id: &str) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        Ok(self.crew_channels.thread_bots(thread_id))
    }

    pub fn crew_thread_channel_snapshot(&self, thread_id: &str) -> Result<ThreadChannelEvent> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        Ok(self.crew_channels.snapshot_event(thread_id))
    }

    pub fn crew_subscribe_thread_channel(&self) -> Result<broadcast::Receiver<ThreadChannelEvent>> {
        self.crew_preview_only()?;
        Ok(self.crew_channels.subscribe())
    }

    pub fn crew_stop_thread_bot(
        self: &Arc<Self>,
        thread_id: &str,
        bot_id: &str,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("bot_id", bot_id)?;
        self.stop_channel_bot(thread_id, bot_id)
    }

    pub fn crew_stop_all_thread_bots(
        self: &Arc<Self>,
        thread_id: &str,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        self.stop_all_channel_bots(thread_id)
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
