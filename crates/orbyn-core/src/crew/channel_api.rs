//! `Core` facade methods for Crew global settings, per-project profiles, SetupProber,
//! ThreadChannelService routing, and per-thread delegated bot summaries / SSE subscriptions.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    CrewBotConfig, CrewGlobalSettings, CrewThreadMode, ProjectCrewProfile, ProjectCrewProfileState,
    SetupProbeProposal, ThreadBotsResponse, ThreadChannelEvent, ThreadChannelState,
    ThreadPostDecision, ThreadPostRequest, ThreadRouteTarget,
};
use tokio::sync::broadcast;

use crate::app::Core;
use crate::crew::channel_router::is_continue_command;
use crate::crew::profile::{ProjectCrewStore, ReviewerSetupError, resolve_reviewer_bot};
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
        self.project_crew_store()
            .profile_with_staleness(project_id, &statuses)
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
        let profile = self
            .project_crew_store()
            .profile_with_staleness(project_id, &statuses)?;
        Ok(resolve_reviewer_bot(&profile, &statuses))
    }

    pub async fn crew_save_project_profile(
        &self,
        project_id: &str,
        profile: ProjectCrewProfile,
    ) -> Result<ProjectCrewProfile> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        self.store.project(project_id)?;
        // Always evaluate against live statuses (even when empty) so Ready cannot be confirmed
        // with nonexistent or unavailable providers.
        let statuses = self.engines.statuses(false).await?;
        self.project_crew_store()
            .save_profile(project_id, profile, Some(&statuses), "person")
    }

    pub async fn crew_probe_project_profile(&self, project_id: &str) -> Result<SetupProbeProposal> {
        self.crew_preview_only()?;
        require_non_empty_id("project_id", project_id)?;
        let project = self.store.project(project_id)?;
        let repo_root = PathBuf::from(&project.path);
        let statuses = self.engines.statuses(false).await?;
        self.project_crew_store().probe_and_propose(
            project_id,
            Some(repo_root.as_path()),
            &statuses,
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

    pub async fn crew_post_thread_channel(
        self: &Arc<Self>,
        thread_id: &str,
        request: &ThreadPostRequest,
    ) -> Result<ThreadPostDecision> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        require_non_empty_id("project_id", &request.project_id)?;
        self.store.project(&request.project_id)?;
        self.runs.ensure_crew_bound(self);
        let global = self.project_crew_store().global_settings()?;
        let statuses = self.engines.statuses(false).await?;
        let profile = self
            .project_crew_store()
            .profile_with_staleness(&request.project_id, &statuses)?;
        let effective_mode = request
            .mode
            .or(profile.default_thread_mode)
            .unwrap_or(global.default_thread_mode);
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
                    && (b.id.eq_ignore_ascii_case(target) || b.name.eq_ignore_ascii_case(target))
            })
            && let Some(bot_id) = self.try_steer_channel_bot(thread_id, target, &request.text)?
        {
            let current = self.crew_channels.thread_bots(thread_id);
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: current.state,
                target: ThreadRouteTarget::DirectBot { bot_id },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: current.bots,
            });
        }
        let decision = self
            .crew_channels
            .post(thread_id, request, &profile, &global)?;
        if decision.state == ThreadChannelState::Dispatched {
            self.kick_channel_drain(request.project_id.clone());
        }
        Ok(decision)
    }
}
