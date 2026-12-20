use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    CREW_MAX_DEPTH, CrewGlobalSettings, EXECUTION_POLICY_VERSION, EngineModels, EngineStatus,
    ProjectCrewProfile, ProjectCrewProfileState, SetupProbeProposal,
};

use super::models::{ResolvedBotModel, is_authoritative_catalog, resolve_bot_model};
use super::prober::SetupProber;
use super::validation::{
    validate_bot_roster, validate_global_settings, validate_profile_transition,
};
use crate::conversation::automations::rfc3339;
use crate::error::{CoreError, Result};
use crate::store::Store;
use crate::util::unix_now;

/// Owner of Region A (`ProjectCrewProfile` and global `CrewGlobalSettings`).
pub struct ProjectCrewStore {
    store: Arc<Store>,
}

impl ProjectCrewStore {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    pub fn global_settings(&self) -> Result<CrewGlobalSettings> {
        self.store.crew_global_settings()
    }

    pub fn save_global_settings(
        &self,
        settings: &CrewGlobalSettings,
        actor: &str,
    ) -> Result<CrewGlobalSettings> {
        let mut normalized = settings.clone();
        validate_global_settings(&self.store, &mut normalized)?;
        self.store.save_crew_global_settings(&normalized, actor)?;
        Ok(normalized)
    }

    /// Reads the stored profile or returns a fresh `Unconfigured` profile.
    pub fn profile(&self, project_id: &str) -> Result<ProjectCrewProfile> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        Ok(self
            .store
            .project_crew_profile(project_id)?
            .unwrap_or_else(|| ProjectCrewProfile::unconfigured(project_id)))
    }

    /// Reads the profile and evaluates staleness against live engine statuses atomically.
    /// If a `Ready` profile becomes `Stale`, persists the `Stale` state durably inside the same transaction.
    pub fn profile_with_staleness(
        &self,
        project_id: &str,
        statuses: &[EngineStatus],
    ) -> Result<ProjectCrewProfile> {
        self.profile_with_staleness_and_models(
            project_id,
            statuses,
            &HashMap::new(),
            &HashMap::new(),
        )
    }

    /// Reads the profile and evaluates staleness against live engine statuses and authoritative
    /// model catalogs atomically. If a `Ready` profile becomes `Stale`, persists `Stale` durably.
    pub fn profile_with_staleness_and_models(
        &self,
        project_id: &str,
        statuses: &[EngineStatus],
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
    ) -> Result<ProjectCrewProfile> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        self.store
            .update_project_crew_profile(project_id, "system:staleness", |mut profile| {
                let prev_state = profile.state;
                let prev_reasons = profile.stale_reasons.clone();
                SetupProber::evaluate_staleness_with_models(
                    &mut profile,
                    statuses,
                    models_by_engine,
                    custom_models_by_engine,
                );
                let changed = profile.state != prev_state || profile.stale_reasons != prev_reasons;
                if changed {
                    if profile.chief_wake_ceiling.is_none() {
                        profile.chief_wake_ceiling = Some(profile.effective_chief_wake_ceiling());
                    }
                    profile.updated_at = rfc3339(unix_now());
                }
                Ok((profile, changed))
            })
    }

    /// Runs `SetupProber`, transitions atomically through `Probing -> Proposed`, and persists the proposal.
    pub fn probe_and_propose(
        &self,
        project_id: &str,
        repo_root: Option<&Path>,
        statuses: &[EngineStatus],
        actor: &str,
    ) -> Result<SetupProbeProposal> {
        self.probe_and_propose_with_models(
            project_id,
            repo_root,
            statuses,
            &HashMap::new(),
            &HashMap::new(),
            actor,
        )
    }

    /// Runs `SetupProber` with live engine model catalogs, transitions atomically through
    /// `Probing -> Proposed`, and persists the proposal.
    pub fn probe_and_propose_with_models(
        &self,
        project_id: &str,
        repo_root: Option<&Path>,
        statuses: &[EngineStatus],
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
        actor: &str,
    ) -> Result<SetupProbeProposal> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        let defaults = self.global_settings()?;
        let mut proposal_out = None;
        self.store
            .update_project_crew_profile(project_id, actor, |current| {
                if !matches!(
                    current.state,
                    ProjectCrewProfileState::Probing | ProjectCrewProfileState::Proposed
                ) {
                    validate_profile_transition(current.state, ProjectCrewProfileState::Probing)?;
                }
                validate_profile_transition(
                    ProjectCrewProfileState::Probing,
                    ProjectCrewProfileState::Proposed,
                )?;
                let mut proposal = SetupProber::probe_with_models(
                    project_id,
                    repo_root,
                    statuses,
                    models_by_engine,
                    custom_models_by_engine,
                    &defaults,
                );
                // Scanning refreshes the roster, stack and checks. Keep both mode choices,
                // including an explicit thread mode that happens to match today's default.
                proposal.profile.work_mode = current.work_mode;
                proposal.profile.default_thread_mode = current.default_thread_mode;
                // Re-probing keeps the pinned or migrated consecutive Chief wake ceiling.
                proposal.profile.chief_wake_ceiling = Some(current.effective_chief_wake_ceiling());
                // Re-probing keeps the effective execution policy: continuous (including the new
                // profile default) stays continuous, an explicit finite policy stays finite, and a
                // legacy record without the field is pinned finite.
                proposal.profile.execution_policy = Some(current.effective_execution_policy());
                let next = proposal.profile.clone();
                proposal_out = Some(proposal);
                Ok((next, true))
            })?;
        Ok(proposal_out.expect("closure always sets proposal"))
    }

    /// Saves/confirms a project's Crew profile atomically, enforcing `max_depth == 1`,
    /// non-empty enabled roster on `Ready`, matching `project_id`, and valid Region A transitions.
    pub fn save_profile(
        &self,
        project_id: &str,
        profile: ProjectCrewProfile,
        statuses: Option<&[EngineStatus]>,
        actor: &str,
    ) -> Result<ProjectCrewProfile> {
        self.save_profile_with_models(
            project_id,
            profile,
            statuses,
            &HashMap::new(),
            &HashMap::new(),
            actor,
        )
    }

    /// Saves/confirms a project's Crew profile atomically, normalizing unique display labels to
    /// canonical model IDs and refusing `Ready` confirmation when an enabled bot's provider is
    /// unavailable or its explicit model is unrecognized by an authoritative catalog.
    pub fn save_profile_with_models(
        &self,
        project_id: &str,
        mut profile: ProjectCrewProfile,
        statuses: Option<&[EngineStatus]>,
        models_by_engine: &HashMap<String, EngineModels>,
        custom_models_by_engine: &HashMap<String, Vec<String>>,
        actor: &str,
    ) -> Result<ProjectCrewProfile> {
        if project_id.trim().is_empty() {
            return Err(CoreError::Invalid("project_id must not be empty".into()));
        }
        if !profile.project_id.trim().is_empty() && profile.project_id != project_id {
            return Err(CoreError::Invalid(format!(
                "profile project_id '{}' does not match path project_id '{project_id}'",
                profile.project_id
            )));
        }
        profile.project_id = project_id.to_owned();
        if profile.max_parallel_bots == 0 {
            return Err(CoreError::Invalid(
                "max_parallel_bots must be at least 1".into(),
            ));
        }
        if profile.turn_budget == 0 {
            return Err(CoreError::Invalid("turn_budget must be at least 1".into()));
        }
        // Enforce StrictDepthOne.
        profile.max_depth = CREW_MAX_DEPTH;
        validate_bot_roster(&self.store, &mut profile.roster)?;

        if profile.state == ProjectCrewProfileState::Ready
            && !profile.roster.iter().any(|b| b.enabled)
        {
            return Err(CoreError::Invalid(
                "cannot confirm profile as ready with zero enabled bots".into(),
            ));
        }

        for bot in profile.roster.iter_mut().filter(|b| b.enabled) {
            if let Some(cat) = models_by_engine
                .get(&bot.provider)
                .filter(|c| is_authoritative_catalog(c))
            {
                let custom = custom_models_by_engine
                    .get(&bot.provider)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if let ResolvedBotModel::MatchedLabel(id) =
                    resolve_bot_model(&bot.model, Some(cat), custom)
                {
                    bot.model = id;
                }
            }
        }

        self.store
            .update_project_crew_profile(project_id, actor, |current| {
                // A legacy client that omits `chief_wake_ceiling` keeps the ceiling already
                // pinned on the stored profile; supplying one replaces it and must be positive.
                // Zero is never a sentinel.
                profile.chief_wake_ceiling = match profile.chief_wake_ceiling {
                    None => Some(current.effective_chief_wake_ceiling()),
                    Some(0) => {
                        return Err(CoreError::Invalid(
                            "chief_wake_ceiling must be at least 1".into(),
                        ));
                    }
                    Some(value) => Some(value),
                };
                // A supplied execution policy must be one this build understands: version 1 with
                // a known finite/continuous mode. Unknown versions or modes are refused on save
                // rather than silently treated as finite or continuous. A client that omits the
                // field keeps the stored/current policy: a legacy record stays finite (old-client
                // omitted save on legacy), explicit finite stays finite, continuous stays
                // continuous, a stored future/unknown policy stays as stored for newer builds,
                // and only a brand-new profile (unconfigured default) inherits continuous v1.
                if let Some(policy) = &profile.execution_policy {
                    if policy.version != EXECUTION_POLICY_VERSION {
                        return Err(CoreError::Invalid(format!(
                            "execution_policy version {} is not supported (expected {EXECUTION_POLICY_VERSION})",
                            policy.version
                        )));
                    }
                    if !policy.mode.is_known() {
                        return Err(CoreError::Invalid(format!(
                            "execution_policy mode '{}' is not supported (expected finite or continuous)",
                            policy.mode.label()
                        )));
                    }
                }
                if profile.execution_policy.is_none() {
                    profile.execution_policy = Some(
                        current
                            .execution_policy
                            .clone()
                            .unwrap_or_else(|| current.effective_execution_policy()),
                    );
                }
                // Reject forbidden transitions like Unconfigured -> Stale or Proposed -> Stale.
                if profile.state != current.state
                    && !matches!(
                        (current.state, profile.state),
                        // Manual setup save directly to Ready from Unconfigured/Proposed/Stale.
                        (
                            ProjectCrewProfileState::Unconfigured
                                | ProjectCrewProfileState::Proposed
                                | ProjectCrewProfileState::Stale,
                            ProjectCrewProfileState::Ready
                        )
                    )
                {
                    validate_profile_transition(current.state, profile.state)?;
                }

                if let Some(live_statuses) = statuses
                    && profile.state == ProjectCrewProfileState::Ready
                {
                    let stale = SetupProber::evaluate_staleness_with_models(
                        &mut profile,
                        live_statuses,
                        models_by_engine,
                        custom_models_by_engine,
                    );
                    if !stale.is_empty() {
                        return Err(CoreError::Invalid(format!(
                            "cannot confirm profile as ready: {}",
                            stale.join("; ")
                        )));
                    }
                }

                if profile.state == ProjectCrewProfileState::Ready {
                    profile.stale_reasons.clear();
                }
                profile.updated_at = rfc3339(unix_now());
                Ok((profile, true))
            })
    }
}
