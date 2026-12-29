//! Fail-closed secret lifecycle, startup hydration, and pre-save model discovery
//! helpers for [`super::HarnessConnectionsManager`].

use std::collections::{BTreeMap, BTreeSet};

use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CustomEndpointSpec, VerificationState, resolve_custom_endpoint,
    validate_extra_headers,
};
use tokio_util::sync::CancellationToken;

use super::{
    DiscoverModelsSpec, HarnessConnectionError, HarnessConnectionsManager, ManagedProviderProfile,
};
use crate::agents::driver::harness::credentials::{
    CredentialError, RedactedSecret, canonical_harness_credential_ref,
    harness_profile_id_from_credential_ref, validate_secret_value,
};
use crate::agents::driver::harness::custom_probe::{
    DiscoverModelsResult, discover_models_for_endpoint,
};
use crate::credentials::HARNESS_SECRET_INSTANCE_PREFIX;

impl HarnessConnectionsManager {
    /// Saves or replaces the write-only API key for an existing keyed profile under
    /// canonical `harness:{profile_id}/API_KEY`, binds it to `profile.normalized_route`
    /// and `profile.revision`, and clears any prior revocation state.
    pub fn save_profile_secret(
        &self,
        profile_id: &str,
        api_key: RedactedSecret,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        validate_secret_value(api_key.expose()).map_err(map_credential_error)?;
        let trimmed_id = profile_id.trim();
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        let entry = state
            .profiles
            .get_mut(trimmed_id)
            .ok_or_else(|| HarnessConnectionError::NotFound(profile_id.to_owned()))?;
        if entry.auth_mode == AuthMode::NoneLocalTrusted {
            return Err(HarnessConnectionError::InvalidCredential(
                "local no-key profile does not accept an API key".into(),
            ));
        }
        let canonical = canonical_harness_credential_ref(&entry.profile_id).ok_or_else(|| {
            HarnessConnectionError::InvalidCredential(
                "profile_id must use letters, digits, '-', '_', or '.' (max 64 chars) to store an API key"
                    .into(),
            )
        })?;
        let previous_ref = entry.credential_ref.clone();
        let had_canonical = previous_ref.as_deref() == Some(canonical.as_str());
        let was_revoked =
            entry.credential_revoked || entry.verification == VerificationState::Restricted;
        self.credentials
            .save_bound_secret(
                &canonical,
                &entry.normalized_route,
                entry.revision,
                &api_key,
            )
            .map_err(map_credential_error)?;

        entry.credential_ref = Some(canonical.clone());
        entry.credential_revoked = false;
        entry.invalidate_probe();
        entry.clear_detected_models();
        let mut updated = entry.clone();
        if let Err(err) = self.save_state(&state) {
            if !had_canonical || was_revoked {
                self.credentials.delete_credential(&canonical);
            } else {
                self.credentials.invalidate_credential_binding(&canonical);
            }
            return Err(err);
        }
        if let Some(old) = previous_ref.as_deref()
            && old != canonical
        {
            self.credentials.invalidate_credential_binding(old);
        }
        self.refresh_has_credential(&mut updated);
        Ok(updated)
    }

    /// Hydrates revision bindings at daemon startup for all persisted non-revoked
    /// keyed profiles whose stored `connection_binding` still matches `normalized_route`.
    pub fn hydrate_bound_credentials(&self) -> Result<usize, HarnessConnectionError> {
        let state = match self.load_state() {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(%error, "failed to load harness connections for startup hydration");
                return Err(error);
            }
        };
        let mut hydrated = 0;
        for profile in state.profiles.values() {
            if profile.auth_mode == AuthMode::NoneLocalTrusted
                || profile.credential_revoked
                || profile.verification == VerificationState::Restricted
            {
                continue;
            }
            let Some(cred_ref) = profile.credential_ref.as_deref() else {
                continue;
            };
            if self
                .credentials
                .bind_revision_if_route_matches(
                    cred_ref,
                    &profile.normalized_route,
                    profile.revision,
                )
                .unwrap_or(false)
            {
                hydrated += 1;
            }
        }
        Ok(hydrated)
    }

    /// Free pre-save `GET /models` discovery (zero metered tokens, zero persistence).
    /// When `profile_id` is passed without `api_key`, uses that profile's already-bound
    /// credential ONLY when the profile is non-revoked and its `normalized_route` matches.
    pub async fn discover_models(
        &self,
        spec: DiscoverModelsSpec,
        cancel: CancellationToken,
    ) -> Result<DiscoverModelsResult, HarnessConnectionError> {
        if let Some(secret) = spec.api_key.as_ref() {
            validate_secret_value(secret.expose()).map_err(map_credential_error)?;
        }
        if spec.auth_mode == AuthMode::NoneLocalTrusted && spec.api_key.is_some() {
            return Err(HarnessConnectionError::InvalidCredential(
                "local no-key endpoint must not include an API key".into(),
            ));
        }

        let existing_profile = if spec.api_key.is_none()
            && let Some(pid) = spec
                .profile_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            Some(self.get_profile(pid)?)
        } else {
            None
        };

        let profile_id = spec
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("discover-preview")
            .to_owned();
        let effective_cred_ref = match spec.auth_mode {
            AuthMode::NoneLocalTrusted => spec.credential_ref.clone(),
            AuthMode::BearerKey | AuthMode::AnthropicApiKey => {
                if spec.api_key.is_some() {
                    Some("discover/API_KEY".to_owned())
                } else if let Some(p) = existing_profile.as_ref() {
                    p.credential_ref.clone()
                } else {
                    spec.credential_ref.clone()
                }
            }
        };

        let custom_spec = CustomEndpointSpec {
            profile_id,
            name: "Model Discovery".to_owned(),
            protocol: spec.protocol,
            url_mode: spec.url_mode,
            endpoint_url: spec.endpoint_url,
            auth_mode: spec.auth_mode,
            credential_ref: effective_cred_ref,
            model_id: "discovery-placeholder".to_owned(),
            explicit_local_trust: spec.explicit_local_trust,
            extra_headers: spec.extra_headers,
        };
        let (mut resolved, preview) = resolve_custom_endpoint(&custom_spec)?;
        validate_extra_headers(&custom_spec.extra_headers)?;

        let secret = match spec.auth_mode {
            AuthMode::NoneLocalTrusted => None,
            AuthMode::BearerKey | AuthMode::AnthropicApiKey => {
                if let Some(ephemeral) = spec.api_key {
                    Some(RedactedSecret::new(ephemeral.expose().trim().to_owned()))
                } else if let Some(profile) = existing_profile {
                    if profile.credential_revoked
                        || profile.verification == VerificationState::Restricted
                    {
                        return Ok(DiscoverModelsResult {
                            discovered_models: Vec::new(),
                            model_details: Vec::new(),
                            models_probe_url: preview.models_probe_url,
                            error: Some("credential has been revoked".into()),
                        });
                    }
                    if resolved.normalized_route != profile.normalized_route
                        || profile.auth_mode != spec.auth_mode
                    {
                        return Ok(DiscoverModelsResult {
                            discovered_models: Vec::new(),
                            model_details: Vec::new(),
                            models_probe_url: preview.models_probe_url,
                            error: Some(CredentialError::BindingMismatch.to_string()),
                        });
                    }
                    resolved.revision = profile.revision.max(1);
                    let plan = AdmittedProviderPlan::from_profile(&resolved, &resolved.model_id, 0)
                        .map_err(orbyn_harness::CustomEndpointError::from)?;
                    match self.credentials.resolve(&plan) {
                        Ok(secret) => secret,
                        Err(err) => {
                            return Ok(DiscoverModelsResult {
                                discovered_models: Vec::new(),
                                model_details: Vec::new(),
                                models_probe_url: preview.models_probe_url,
                                error: Some(err.to_string()),
                            });
                        }
                    }
                } else {
                    let persisted = self.load_state()?;
                    let cred_ref = resolved.credential_ref.as_deref().unwrap_or("");
                    if cred_ref
                        .to_ascii_lowercase()
                        .starts_with(HARNESS_SECRET_INSTANCE_PREFIX)
                    {
                        let owner = harness_profile_id_from_credential_ref(cred_ref)
                            .and_then(|id| persisted.profiles.get(id));
                        match owner {
                            None => {
                                return Ok(DiscoverModelsResult {
                                    discovered_models: Vec::new(),
                                    model_details: Vec::new(),
                                    models_probe_url: preview.models_probe_url,
                                    error: Some(CredentialError::Missing.to_string()),
                                });
                            }
                            Some(profile)
                                if profile.credential_revoked
                                    || profile.verification == VerificationState::Restricted =>
                            {
                                return Ok(DiscoverModelsResult {
                                    discovered_models: Vec::new(),
                                    model_details: Vec::new(),
                                    models_probe_url: preview.models_probe_url,
                                    error: Some("credential has been revoked".into()),
                                });
                            }
                            Some(profile)
                                if resolved.normalized_route != profile.normalized_route
                                    || profile.auth_mode != spec.auth_mode =>
                            {
                                return Ok(DiscoverModelsResult {
                                    discovered_models: Vec::new(),
                                    model_details: Vec::new(),
                                    models_probe_url: preview.models_probe_url,
                                    error: Some(CredentialError::BindingMismatch.to_string()),
                                });
                            }
                            Some(profile) => {
                                resolved.revision = profile.revision.max(1);
                            }
                        }
                    } else if persisted.profiles.values().any(|p| {
                        p.credential_ref.as_deref() == Some(cred_ref)
                            && (p.credential_revoked
                                || p.verification == VerificationState::Restricted)
                    }) {
                        return Ok(DiscoverModelsResult {
                            discovered_models: Vec::new(),
                            model_details: Vec::new(),
                            models_probe_url: preview.models_probe_url,
                            error: Some("credential has been revoked".into()),
                        });
                    }
                    let plan = AdmittedProviderPlan::from_profile(&resolved, &resolved.model_id, 0)
                        .map_err(orbyn_harness::CustomEndpointError::from)?;
                    match self.credentials.resolve(&plan) {
                        Ok(secret) => secret,
                        Err(err) => {
                            return Ok(DiscoverModelsResult {
                                discovered_models: Vec::new(),
                                model_details: Vec::new(),
                                models_probe_url: preview.models_probe_url,
                                error: Some(err.to_string()),
                            });
                        }
                    }
                }
            }
        };

        discover_models_for_endpoint(&custom_spec, secret, cancel)
            .await
            .map_err(HarnessConnectionError::from)
    }

    pub(super) fn rollback_uncommitted_upsert_secret(
        &self,
        saved_new_secret: Option<&str>,
        prev: Option<&ManagedProviderProfile>,
        old_cred_ref: Option<&str>,
    ) {
        let Some(cred_ref) = saved_new_secret else {
            return;
        };
        let prev_was_revoked = prev.is_some_and(|p| {
            p.credential_revoked || p.verification == VerificationState::Restricted
        });
        let prev_had_ref = old_cred_ref == Some(cred_ref);
        if prev.is_none() || !prev_had_ref || prev_was_revoked {
            self.credentials.delete_credential(cred_ref);
        } else {
            self.credentials.invalidate_credential_binding(cred_ref);
        }
    }

    pub(super) fn reconcile_upsert_credentials(
        &self,
        managed: &ManagedProviderProfile,
        old_cred_ref: Option<&str>,
        saved_new_secret: Option<&str>,
        endpoint_changed: bool,
        switched_away_from_keyed: bool,
    ) {
        if let Some(new_ref) = saved_new_secret {
            if let Some(old) = old_cred_ref
                && old != new_ref
            {
                self.credentials.invalidate_credential_binding(old);
            }
        } else if switched_away_from_keyed {
            if let Some(old) = old_cred_ref {
                if canonical_harness_credential_ref(&managed.profile_id).as_deref() == Some(old) {
                    self.credentials.delete_credential(old);
                } else {
                    self.credentials.invalidate_credential_binding(old);
                }
            }
        } else if endpoint_changed {
            // CRITICAL fail-closed invariant: route/protocol/url_mode/auth_mode/local_trust
            // changed without a new api_key. Invalidate in-memory and persisted bindings.
            if let Some(old) = old_cred_ref {
                self.credentials.invalidate_credential_binding(old);
            }
            if let Some(cur) = managed.credential_ref.as_deref()
                && old_cred_ref != Some(cur)
            {
                self.credentials.invalidate_credential_binding(cur);
            }
        } else {
            if let Some(old) = old_cred_ref
                && managed.credential_ref.as_deref() != Some(old)
            {
                self.credentials.invalidate_credential_binding(old);
            }
            if !managed.credential_revoked
                && let Some(cur) = managed.credential_ref.as_deref()
            {
                let _ = self.credentials.bind_revision_if_route_matches(
                    cur,
                    &managed.normalized_route,
                    managed.revision,
                );
            }
        }
    }

    pub(super) fn refresh_has_credential(&self, profile: &mut ManagedProviderProfile) {
        profile.has_credential = match profile.auth_mode {
            AuthMode::NoneLocalTrusted => false,
            AuthMode::BearerKey | AuthMode::AnthropicApiKey => {
                !profile.credential_revoked
                    && profile.verification != VerificationState::Restricted
                    && profile.credential_ref.as_deref().is_some_and(|cred_ref| {
                        self.credentials.has_bound_credential(
                            cred_ref,
                            &profile.normalized_route,
                            profile.revision,
                        )
                    })
            }
        };
    }
}

pub(super) fn resolve_upsert_credential_ref(
    profile_id: &str,
    auth_mode: AuthMode,
    spec_cred_ref: Option<&str>,
    has_api_key: bool,
    existing_profiles: &BTreeMap<String, ManagedProviderProfile>,
) -> Result<Option<String>, HarnessConnectionError> {
    let trimmed_id = profile_id.trim();
    let prev = existing_profiles.get(trimmed_id);
    let trimmed_ref = spec_cred_ref.map(str::trim).filter(|r| !r.is_empty());

    // Any harness-namespaced credential_ref MUST be this profile's exact canonical slot.
    if let Some(explicit) = trimmed_ref
        && explicit
            .to_ascii_lowercase()
            .starts_with(HARNESS_SECRET_INSTANCE_PREFIX)
        && canonical_harness_credential_ref(trimmed_id).as_deref() != Some(explicit)
    {
        return Err(HarnessConnectionError::InvalidCredential(
            "harness credential_ref must match canonical harness:{profile_id}/API_KEY for this profile"
                .into(),
        ));
    }

    let candidate = match auth_mode {
        AuthMode::NoneLocalTrusted => {
            if has_api_key {
                return Err(HarnessConnectionError::InvalidCredential(
                    "local no-key profile must not include an API key".into(),
                ));
            }
            trimmed_ref.map(str::to_owned)
        }
        AuthMode::BearerKey | AuthMode::AnthropicApiKey => {
            if has_api_key {
                let canonical = canonical_harness_credential_ref(trimmed_id).ok_or_else(|| {
                    HarnessConnectionError::InvalidCredential(
                        "profile_id must use letters, digits, '-', '_', or '.' (max 64 chars) to store an API key"
                            .into(),
                    )
                })?;
                if let Some(explicit) = trimmed_ref
                    && explicit != canonical
                {
                    return Err(HarnessConnectionError::InvalidCredential(
                        "do not specify a different credential_ref when providing api_key".into(),
                    ));
                }
                Some(canonical)
            } else if let Some(explicit) = trimmed_ref {
                Some(explicit.to_owned())
            } else if let Some(prev_ref) = prev
                .and_then(|p| p.credential_ref.as_deref())
                .map(str::trim)
                .filter(|r| !r.is_empty())
            {
                Some(prev_ref.to_owned())
            } else {
                canonical_harness_credential_ref(trimmed_id)
            }
        }
    };

    if let Some(ref resolved) = candidate
        && existing_profiles.values().any(|other| {
            other.profile_id != trimmed_id
                && other.credential_ref.as_deref() == Some(resolved.as_str())
        })
    {
        return Err(HarnessConnectionError::InvalidCredential(
            "credential_ref is already claimed by another harness profile".into(),
        ));
    }

    Ok(candidate)
}

pub(super) fn normalize_allowed_models(
    supplied: Option<&[String]>,
    primary_model: &str,
) -> Result<Option<Vec<String>>, HarnessConnectionError> {
    let Some(list) = supplied else {
        return Ok(None);
    };
    let primary = primary_model.trim();
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len().saturating_add(1));
    for raw in list {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().any(char::is_control) {
            return Err(HarnessConnectionError::InvalidModelId(
                "allowed_models entries must not contain control characters".into(),
            ));
        }
        if seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
        }
    }
    if !primary.is_empty() && !seen.contains(primary) {
        out.insert(0, primary.to_owned());
    }
    Ok(Some(out))
}

pub(super) fn map_credential_error(error: CredentialError) -> HarnessConnectionError {
    match error {
        CredentialError::Damaged | CredentialError::PublicationUncertain => {
            HarnessConnectionError::LocalCredentialStore
        }
        CredentialError::InvalidSecret => HarnessConnectionError::InvalidCredential(
            "the API key is empty, too long, or contains invalid characters".into(),
        ),
        CredentialError::Blocked(_) => HarnessConnectionError::CredentialBlocked,
        CredentialError::AccessDenied(_) => HarnessConnectionError::KeychainAccessDenied,
        CredentialError::StoreUnavailable(ref msg) if msg.contains("unavailable") => {
            HarnessConnectionError::CredentialUnavailable
        }
        CredentialError::StoreUnavailable(_) => HarnessConnectionError::CredentialStoreFailed,
        CredentialError::Missing
        | CredentialError::BindingMismatch
        | CredentialError::Revoked
        | CredentialError::UnsupportedAuthMode => {
            HarnessConnectionError::InvalidCredential(error.to_string())
        }
    }
}
