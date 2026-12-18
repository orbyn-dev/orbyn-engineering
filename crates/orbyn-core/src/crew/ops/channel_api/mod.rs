//! `Core` facade methods for Crew global settings, per-project profiles, SetupProber,
//! ThreadChannelService routing, and per-thread delegated bot summaries / SSE subscriptions.

mod control;
pub(crate) mod direct;
mod roster;
pub(crate) mod roster_kernel;

#[cfg(test)]
mod roster_kernel_tests;

pub(crate) use direct::settle_after_restart;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    BotFaceShape, BotFaceStyle, CrewBotConfig, CrewBotRole, CrewGlobalSettings, EngineModels,
    EngineStatus, ProjectCrewProfile, ProjectCrewProfileState, SetupProbeProposal, Thread,
};

use crate::agents::provider_facts::ProviderFacts;
use crate::agents::selection::is_default_model_sentinel;
use crate::app::Core;
use crate::crew::profile::{
    ProjectCrewStore, ReviewerSetupError, custom_models_for_engine, resolve_reviewer_bot,
};
use crate::error::{CoreError, Result};

pub(super) fn require_non_empty_id(field: &str, value: &str) -> Result<()> {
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

pub(super) fn canonical_bot_defaults(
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

pub(super) fn resolve_persisted_bot_identity(
    raw_id: &str,
    project_roster: &[CrewBotConfig],
    global_roster: &[CrewBotConfig],
    default_face_style: BotFaceStyle,
) -> (
    String,
    String,
    CrewBotRole,
    BotFaceShape,
    BotFaceStyle,
    String,
) {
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
                cfg.face_style,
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
                    cfg.face_style,
                    cfg.face_color.clone(),
                );
            }
        }
        return (
            raw_id.to_owned(),
            default_name.to_owned(),
            role,
            default_shape,
            default_face_style,
            default_color.to_owned(),
        );
    }
    (
        raw_id.to_owned(),
        raw_id.to_owned(),
        CrewBotRole::Custom,
        BotFaceShape::Circle,
        default_face_style,
        "#64748B".to_owned(),
    )
}

pub(super) fn is_newer_worker_candidate(candidate: &Thread, existing: &Thread) -> bool {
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
            self.crew.channels.on_project_profile_ready(project_id);
            if !self
                .crew
                .bot_drain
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
        &self.crew.bot_drain
    }
}

#[cfg(test)]
mod tests;
