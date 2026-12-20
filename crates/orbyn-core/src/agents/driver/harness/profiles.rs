//! Registry and run-admission gate for direct provider profiles.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProfile, ProviderValidationError,
    VerificationState, is_loopback_route, normalize_and_validate_route,
};
use thiserror::Error;

/// Errors returned by [`ProviderProfileRegistry`]. Never carries secret values.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ProfileError {
    #[error("provider profile '{0}' not found")]
    NotFound(String),
    #[error("provider profile '{0}' already exists")]
    DuplicateProfile(String),
    #[error("model '{requested}' is not allowed for provider profile '{profile_id}'")]
    UnknownModel {
        profile_id: String,
        requested: String,
    },
    #[error(
        "endpoint changed for provider profile '{profile_id}'; credential binding must be reconfirmed"
    )]
    EndpointReconfirmationRequired { profile_id: String },
    #[error(transparent)]
    Validation(#[from] ProviderValidationError),
}

#[derive(Clone, Debug)]
struct RegisteredProfile {
    profile: ProviderProfile,
    allowed_models: BTreeSet<String>,
    binding_confirmed_revision: Option<u64>,
}

/// In-memory registry of named direct provider profiles.
///
/// Supports multiple profiles sharing the same `model_id` with distinct
/// `profile_id`, `normalized_route`, and credential bindings.
#[derive(Clone, Debug, Default)]
pub struct ProviderProfileRegistry {
    profiles: BTreeMap<String, RegisteredProfile>,
}

impl ProviderProfileRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a provider profile after normalizing and validating its route,
    /// model ID, and authentication mode.
    pub fn register(&mut self, profile: ProviderProfile) -> Result<ProviderProfile, ProfileError> {
        self.register_with_models(profile, std::iter::empty())
    }

    /// Registers a provider profile along with additional allowed model IDs.
    pub fn register_with_models(
        &mut self,
        mut profile: ProviderProfile,
        extra_models: impl IntoIterator<Item = String>,
    ) -> Result<ProviderProfile, ProfileError> {
        let profile_id = profile.profile_id.trim();
        if profile_id.is_empty() {
            return Err(ProfileError::Validation(
                ProviderValidationError::EmptyProfileId,
            ));
        }
        if self.profiles.contains_key(profile_id) {
            return Err(ProfileError::DuplicateProfile(profile_id.to_owned()));
        }

        let model_id = profile.model_id.trim();
        if model_id.is_empty() || model_id.chars().any(char::is_control) {
            return Err(ProfileError::Validation(
                ProviderValidationError::EmptyModelId,
            ));
        }

        let normalized_route =
            normalize_and_validate_route(&profile.base_url, profile.explicit_local_trust)?;

        validate_auth_for_route(
            profile.auth_mode,
            profile.explicit_local_trust,
            profile.credential_ref.as_deref(),
            &normalized_route,
        )?;

        profile.profile_id = profile_id.to_owned();
        profile.model_id = model_id.to_owned();
        profile.normalized_route = normalized_route;
        profile.credential_ref = profile.credential_ref.map(|r| r.trim().to_owned());
        if profile.revision == 0 {
            profile.revision = 1;
        }

        let mut allowed_models = BTreeSet::new();
        allowed_models.insert(profile.model_id.clone());
        for extra in extra_models {
            let trimmed = extra.trim();
            if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
                return Err(ProfileError::Validation(
                    ProviderValidationError::EmptyModelId,
                ));
            }
            allowed_models.insert(trimmed.to_owned());
        }

        let confirmed_rev = match profile.auth_mode {
            AuthMode::NoneLocalTrusted => None,
            AuthMode::BearerKey | AuthMode::AnthropicApiKey => Some(profile.revision),
        };

        let out = profile.clone();
        self.profiles.insert(
            profile.profile_id.clone(),
            RegisteredProfile {
                profile,
                allowed_models,
                binding_confirmed_revision: confirmed_rev,
            },
        );
        Ok(out)
    }

    /// Adds an additional allowed model ID to an existing profile.
    pub fn allow_model(
        &mut self,
        profile_id: &str,
        model_id: impl Into<String>,
    ) -> Result<(), ProfileError> {
        let entry = self
            .profiles
            .get_mut(profile_id)
            .ok_or_else(|| ProfileError::NotFound(profile_id.to_owned()))?;
        let model = model_id.into();
        let trimmed = model.trim();
        if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
            return Err(ProfileError::Validation(
                ProviderValidationError::EmptyModelId,
            ));
        }
        entry.allowed_models.insert(trimmed.to_owned());
        Ok(())
    }

    /// Returns a registered profile by ID.
    pub fn get(&self, profile_id: &str) -> Option<&ProviderProfile> {
        self.profiles.get(profile_id).map(|entry| &entry.profile)
    }

    /// Lists all registered profiles in deterministic `profile_id` order.
    pub fn list(&self) -> Vec<&ProviderProfile> {
        self.profiles.values().map(|entry| &entry.profile).collect()
    }

    /// Records updated verification state and observed capability snapshot for a profile.
    pub fn set_verification(
        &mut self,
        profile_id: &str,
        verification: VerificationState,
        capabilities: CapabilitySnapshot,
    ) -> Result<ProviderProfile, ProfileError> {
        let entry = self
            .profiles
            .get_mut(profile_id)
            .ok_or_else(|| ProfileError::NotFound(profile_id.to_owned()))?;
        entry.profile.verification = verification;
        entry.profile.capabilities = capabilities;
        Ok(entry.profile.clone())
    }

    /// Updates a profile's endpoint URL.
    ///
    /// Bumps `revision`, resets `verification` to [`VerificationState::Configured`],
    /// clears observed capability flags, and invalidates previous credential
    /// bindings until explicitly reconfirmed via [`Self::reconfirm_binding`].
    pub fn update_endpoint(
        &mut self,
        profile_id: &str,
        new_base_url: &str,
    ) -> Result<ProviderProfile, ProfileError> {
        let entry = self
            .profiles
            .get_mut(profile_id)
            .ok_or_else(|| ProfileError::NotFound(profile_id.to_owned()))?;

        let normalized_route =
            normalize_and_validate_route(new_base_url, entry.profile.explicit_local_trust)?;
        validate_auth_for_route(
            entry.profile.auth_mode,
            entry.profile.explicit_local_trust,
            entry.profile.credential_ref.as_deref(),
            &normalized_route,
        )?;

        entry.profile.base_url = new_base_url.to_owned();
        entry.profile.normalized_route = normalized_route;
        entry.profile.revision = entry.profile.revision.saturating_add(1);
        entry.profile.verification = VerificationState::Configured;
        entry.profile.capabilities.observed_tools = None;
        entry.profile.capabilities.observed_streaming = None;
        entry.profile.capabilities.version = entry.profile.capabilities.version.saturating_add(1);
        entry.binding_confirmed_revision = None;

        Ok(entry.profile.clone())
    }

    /// Explicitly reconfirms the credential binding at the profile's current revision
    /// after an endpoint change.
    pub fn reconfirm_binding(&mut self, profile_id: &str) -> Result<u64, ProfileError> {
        let entry = self
            .profiles
            .get_mut(profile_id)
            .ok_or_else(|| ProfileError::NotFound(profile_id.to_owned()))?;
        entry.binding_confirmed_revision = Some(entry.profile.revision);
        Ok(entry.profile.revision)
    }

    /// Admits a run against a registered profile, pinning its revision, route,
    /// auth mode, model ID, and capability snapshot into an immutable plan.
    pub fn admit(
        &self,
        profile_id: &str,
        requested_model: &str,
        require_tools: bool,
    ) -> Result<AdmittedProviderPlan, ProfileError> {
        let entry = self
            .profiles
            .get(profile_id)
            .ok_or_else(|| ProfileError::NotFound(profile_id.to_owned()))?;

        let model = requested_model.trim();
        if model.is_empty() || model.chars().any(char::is_control) {
            return Err(ProfileError::Validation(
                ProviderValidationError::EmptyModelId,
            ));
        }
        if !entry.allowed_models.contains(model) {
            return Err(ProfileError::UnknownModel {
                profile_id: entry.profile.profile_id.clone(),
                requested: model.to_owned(),
            });
        }

        if matches!(
            entry.profile.auth_mode,
            AuthMode::BearerKey | AuthMode::AnthropicApiKey
        ) && entry.binding_confirmed_revision != Some(entry.profile.revision)
        {
            return Err(ProfileError::EndpointReconfirmationRequired {
                profile_id: entry.profile.profile_id.clone(),
            });
        }

        let requested_tool_count = usize::from(require_tools);
        let plan = AdmittedProviderPlan::from_profile(&entry.profile, model, requested_tool_count)?;
        Ok(plan)
    }
}

fn validate_auth_for_route(
    auth_mode: AuthMode,
    explicit_local_trust: bool,
    credential_ref: Option<&str>,
    normalized_route: &str,
) -> Result<(), ProfileError> {
    match auth_mode {
        AuthMode::NoneLocalTrusted => {
            if !explicit_local_trust || !is_loopback_route(normalized_route) {
                return Err(ProfileError::Validation(
                    ProviderValidationError::UntrustedNoKeyAuth,
                ));
            }
            if credential_ref.is_some() {
                return Err(ProfileError::Validation(
                    ProviderValidationError::UnexpectedCredentialRef,
                ));
            }
        }
        AuthMode::BearerKey | AuthMode::AnthropicApiKey => {
            let has_ref = credential_ref.is_some_and(|r| !r.trim().is_empty());
            if !has_ref {
                return Err(ProfileError::Validation(
                    ProviderValidationError::MissingCredentialRef,
                ));
            }
        }
    }
    Ok(())
}
