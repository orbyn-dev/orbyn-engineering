//! Persistent harness provider profiles, destination-bound revocation,
//! session revision pinning, and effective inherited model resolution.

mod evidence;
pub use evidence::{ModelEvidence, ProbeBinding};
mod local;
mod model_settings;
pub use model_settings::HarnessModelSettings;
mod recovery;
mod revision;
mod scheduled;
mod secrets;
mod types;

#[cfg(test)]
mod acl_recovery_tests;
#[cfg(test)]
mod secret_tests;
#[cfg(test)]
mod security_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use orbyn_harness::{
    AuthMode, CustomEndpointSpec, VerificationState, resolve_custom_endpoint,
    validate_extra_headers,
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::credentials::{
    CredentialStatus, HarnessCredentialResolver, canonical_harness_credential_ref,
    validate_secret_value,
};
use crate::agents::driver::harness::custom_probe::{
    ProbePolicy, ProbeStatus, probe_custom_endpoint_at_revision,
};
use crate::store::Store;

use secrets::{map_credential_error, normalize_allowed_models, resolve_upsert_credential_ref};
pub use types::{
    DiscoverModelsSpec, EffectiveModelSelection, EffectiveScope, HarnessConnectionError,
    ManagedProviderProfile, ProfileConnectionTestResult, ScopeModelSelection, UpsertProfileSpec,
};

const STORAGE_KEY: &str = "harness_connections:state";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedConnectionsState {
    #[serde(default)]
    profiles: BTreeMap<String, ManagedProviderProfile>,
    #[serde(default)]
    selections: BTreeMap<String, ScopeModelSelection>,
    #[serde(skip)]
    pending: recovery::Pending,
}

/// Persistent manager for direct harness provider profiles and scoped defaults.
pub struct HarnessConnectionsManager {
    store: Arc<Store>,
    credentials: Arc<dyn HarnessCredentialResolver>,
    write_lock: Mutex<()>,
}

impl HarnessConnectionsManager {
    pub fn new(store: Arc<Store>, credentials: Arc<dyn HarnessCredentialResolver>) -> Self {
        Self {
            store,
            credentials,
            write_lock: Mutex::new(()),
        }
    }

    pub(crate) fn credentials(&self) -> Arc<dyn HarnessCredentialResolver> {
        Arc::clone(&self.credentials)
    }

    pub fn list_profiles(&self) -> Result<Vec<ManagedProviderProfile>, HarnessConnectionError> {
        let mut profiles: Vec<ManagedProviderProfile> =
            self.load_state()?.profiles.into_values().collect();
        for profile in &mut profiles {
            self.refresh_read_status(profile)?;
        }
        Ok(profiles)
    }

    pub fn get_profile(
        &self,
        profile_id: &str,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let mut profile = self
            .load_state()?
            .profiles
            .get(profile_id.trim())
            .cloned()
            .ok_or_else(|| HarnessConnectionError::NotFound(profile_id.to_owned()))?;
        self.refresh_read_status(&mut profile)?;
        Ok(profile)
    }

    /// Creates or updates a profile, rejecting case-insensitive duplicate names
    /// across distinct IDs, atomically saving any supplied write-only `api_key`,
    /// bumping `revision` when the endpoint changes, and invalidating old key
    /// bindings whenever `normalized_route` changes without a new `api_key`.
    pub fn upsert_profile(
        &self,
        spec: UpsertProfileSpec,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        self.upsert_profile_if_revision(spec, None)
    }

    pub fn upsert_profile_if_revision(
        &self,
        mut spec: UpsertProfileSpec,
        expected_revision: Option<u64>,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let api_key = spec.api_key.take();
        if let Some(secret) = api_key.as_ref() {
            validate_secret_value(secret.expose()).map_err(map_credential_error)?;
        }
        let curated_models =
            normalize_allowed_models(spec.allowed_models.as_deref(), &spec.model_id)?;

        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        let prev = state.profiles.get(spec.profile_id.trim()).cloned();
        let current_revision = prev.as_ref().map_or(0, |p| p.revision);
        revision::check(&spec.profile_id, expected_revision, current_revision)?;

        let effective_cred_ref = resolve_upsert_credential_ref(
            &spec.profile_id,
            spec.auth_mode,
            spec.credential_ref.as_deref(),
            api_key.is_some(),
            &state.profiles,
        )?;

        let custom_spec = CustomEndpointSpec {
            profile_id: spec.profile_id.clone(),
            name: spec.name.clone(),
            protocol: spec.protocol,
            url_mode: spec.url_mode,
            endpoint_url: spec.endpoint_url.clone(),
            auth_mode: spec.auth_mode,
            credential_ref: effective_cred_ref,
            model_id: spec.model_id.clone(),
            explicit_local_trust: spec.explicit_local_trust,
            extra_headers: spec.extra_headers.clone(),
        };
        let (resolved, preview) = resolve_custom_endpoint(&custom_spec)?;
        let extra_headers = validate_extra_headers(&spec.extra_headers)?;

        let name_key = resolved.name.to_ascii_lowercase();
        if let Some(other) = state.profiles.values().find(|p| {
            p.profile_id != resolved.profile_id && p.name.to_ascii_lowercase() == name_key
        }) {
            return Err(HarnessConnectionError::DuplicateName {
                name: resolved.name,
                existing_profile_id: other.profile_id.clone(),
            });
        }

        let initial_models = curated_models
            .clone()
            .unwrap_or_else(|| vec![resolved.model_id.clone()]);
        let mut managed = ManagedProviderProfile {
            profile_id: resolved.profile_id.clone(),
            name: resolved.name,
            protocol: resolved.protocol,
            url_mode: spec.url_mode,
            endpoint_url: spec.endpoint_url.trim().to_owned(),
            normalized_route: resolved.normalized_route.clone(),
            is_local_loopback: preview.is_loopback,
            explicit_local_trust: resolved.explicit_local_trust,
            auth_mode: resolved.auth_mode,
            credential_ref: resolved.credential_ref.clone(),
            credential_revoked: false,
            has_credential: false,
            credential_status: CredentialStatus::Missing,
            legacy_key_possible: prev.as_ref().is_some_and(|p| p.legacy_key_possible),
            model_id: resolved.model_id.clone(),
            allowed_models: initial_models,
            model_settings: BTreeMap::new(),
            model_evidence: BTreeMap::new(),
            probe_generation: ulid::Ulid::generate().to_string(),
            extra_headers,
            verification: VerificationState::Configured,
            capabilities: preview.capabilities.to_snapshot(spec.max_context_tokens),
            endpoint_capabilities: preview.capabilities,
            tools_permitted: false,
            revision: match &prev {
                Some(existing) => existing.revision,
                None => revision::next(self.retired_revision()?)?,
            },
        };

        let mut endpoint_changed = false;
        if let Some(prev) = prev.as_ref() {
            let route_changed = prev.normalized_route != managed.normalized_route;
            endpoint_changed = route_changed
                || prev.protocol != managed.protocol
                || prev.url_mode != managed.url_mode
                || prev.auth_mode != managed.auth_mode
                || prev.explicit_local_trust != managed.explicit_local_trust;
            let cred_changed = prev.credential_ref != managed.credential_ref;
            if endpoint_changed || cred_changed {
                managed.revision = revision::next(prev.revision.max(self.retired_revision()?))?;
                if prev.owns_key() {
                    managed.credential_status = CredentialStatus::BindingMismatch;
                }
                managed.capabilities.max_context_tokens = spec
                    .max_context_tokens
                    .or(prev.capabilities.max_context_tokens);
                managed.capabilities.version = prev.capabilities.version.saturating_add(1);
                managed.credential_revoked = if cred_changed || api_key.is_some() {
                    false
                } else {
                    prev.credential_revoked
                };
            } else {
                let probe_inputs_changed = prev.model_id != managed.model_id
                    || prev.extra_headers != managed.extra_headers;
                managed.revision = prev.revision;
                managed.credential_status = prev.credential_status;
                managed.capabilities = prev.capabilities.clone();
                if spec.max_context_tokens.is_some() {
                    managed.capabilities.max_context_tokens = spec.max_context_tokens;
                }
                managed.endpoint_capabilities = prev.endpoint_capabilities;
                managed.credential_revoked = if api_key.is_some() {
                    false
                } else {
                    prev.credential_revoked
                };
                if curated_models.is_none() {
                    managed.allowed_models = prev.allowed_models.clone();
                    if !managed
                        .allowed_models
                        .iter()
                        .any(|m| m == &managed.model_id)
                    {
                        managed.allowed_models.push(managed.model_id.clone());
                    }
                }
                if probe_inputs_changed || api_key.is_some() {
                    managed.invalidate_probe();
                } else {
                    managed.verification = prev.verification;
                    managed.probe_generation = prev.probe_generation.clone();
                }
            }
            managed.tools_permitted = managed.capabilities.tools_verified(managed.verification);
        }

        state
            .pending
            .edited(&managed.profile_id, spec.model_settings.as_ref());
        model_settings::apply_settings(
            &mut managed,
            &mut spec,
            prev.as_ref(),
            api_key.as_ref().map(|key| key.expose()),
        )?;
        if let Some(previous) = prev.as_ref() {
            managed.retain_evidence(previous);
        }
        let old = prev.as_ref().and_then(|p| p.credential_ref.as_deref());
        if let Some(secret) = api_key {
            self.commit_secret(&mut state, &mut managed, &secret)?;
            if let Some(old) = old
                && Some(old) != managed.credential_ref.as_deref()
            {
                self.credentials.invalidate_credential_binding(old);
            }
        } else {
            state
                .profiles
                .insert(managed.profile_id.clone(), managed.clone());
            self.save_state(&state)?;
            self.reconcile_upsert_credentials(&managed, old, endpoint_changed)?;
        }
        self.refresh_has_credential(&mut managed);
        Ok(managed)
    }

    pub fn delete_profile_if_revision(
        &self,
        profile_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<(), HarnessConnectionError> {
        let trimmed = profile_id.trim();
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        let Some(removed) = state.profiles.remove(trimmed) else {
            return Err(HarnessConnectionError::NotFound(profile_id.to_owned()));
        };
        revision::check(trimmed, expected_revision, removed.revision)?;
        self.retire_revision(removed.revision)?;
        state.remove_profile_selections(trimmed);
        self.save_state(&state)?;

        let canonical = canonical_harness_credential_ref(&removed.profile_id);
        if let Some(ref canon) = canonical
            && removed.owns_key()
        {
            self.delete_key(canon)?;
        }
        if let Some(cred_ref) = removed.credential_ref.as_deref()
            && canonical.as_deref() != Some(cred_ref)
        {
            self.credentials.invalidate_credential_binding(cred_ref);
        }
        Ok(())
    }

    pub fn revoke_profile_credential_if_revision(
        &self,
        profile_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        let entry = state
            .profiles
            .get_mut(profile_id.trim())
            .ok_or_else(|| HarnessConnectionError::NotFound(profile_id.to_owned()))?;
        revision::check(profile_id.trim(), expected_revision, entry.revision)?;
        if self.credentials.uses_local_store() && entry.owns_key() {
            entry.revision = revision::next(entry.revision.max(self.retired_revision()?))?;
        }
        entry.credential_revoked = true;
        entry.credential_status = CredentialStatus::Revoked;
        entry.has_credential = false;
        entry.invalidate_probe();
        entry.clear_detected_models();
        let mut updated = entry.clone();
        self.save_state(&state)?;
        if let Some(cred_ref) = updated.credential_ref.as_deref() {
            if canonical_harness_credential_ref(&updated.profile_id).as_deref() == Some(cred_ref) {
                self.delete_key(cred_ref)?;
            } else {
                self.credentials.revoke_credential(cred_ref);
            }
        }
        self.refresh_has_credential(&mut updated);
        Ok(updated)
    }

    pub async fn test_bound_model_connection(
        &self,
        profile_id: &str,
        model_id: Option<&str>,
        expected: Option<ProbeBinding>,
        policy: ProbePolicy,
        cancel: CancellationToken,
    ) -> Result<ProfileConnectionTestResult, HarnessConnectionError> {
        let profile = self.get_profile(profile_id)?;
        if expected.is_some_and(|binding| !binding.matches(&profile)) {
            return Err(HarnessConnectionError::InvalidScope(
                "Connection changed. Refresh and test again.".into(),
            ));
        }
        let model_id = model_id.unwrap_or(&profile.model_id).to_owned();
        if !profile.allows_model(&model_id) {
            return Err(HarnessConnectionError::InvalidModelId(
                "Choose an enabled model to test.".into(),
            ));
        }

        let start_rev = profile.revision;
        if profile.credential_revoked || profile.verification == VerificationState::Restricted {
            return Ok(ProfileConnectionTestResult {
                model_id,
                final_request_url: profile.normalized_route.clone(),
                models_probe_url: None,
                metered_tokens_sent: false,
                discovered_models: Vec::new(),
                model_details: Vec::new(),
                manual_model_fallback: true,
                verification: VerificationState::Restricted,
                capabilities: profile.capabilities.clone(),
                profile,
                status: "failed".to_owned(),
                error: Some("credential has been revoked".to_owned()),
            });
        }

        let mut spec = profile.to_custom_endpoint_spec();
        spec.model_id = model_id.clone();
        let outcome = probe_custom_endpoint_at_revision(
            &spec,
            start_rev,
            self.credentials.as_ref(),
            &policy,
            cancel,
        )
        .await?;
        let (status, error, ok) = match &outcome.status {
            ProbeStatus::Reachable => ("reachable".to_owned(), outcome.diagnostic.clone(), true),
            ProbeStatus::TextVerified => {
                ("text_verified".to_owned(), outcome.diagnostic.clone(), true)
            }
            ProbeStatus::ToolsVerified => (
                "tools_verified".to_owned(),
                outcome.diagnostic.clone(),
                true,
            ),
            ProbeStatus::Unsupported => {
                ("unsupported".to_owned(), outcome.diagnostic.clone(), false)
            }
            ProbeStatus::Failed(msg) => ("failed".to_owned(), Some(msg.clone()), false),
        };

        let mut updated = {
            let _guard = self.lock_writes()?;
            let mut state = self.load_state()?;
            match state.profiles.get_mut(&profile.profile_id) {
                Some(entry)
                    if entry.probe_generation != profile.probe_generation
                        || entry.revision != start_rev
                        || entry.capabilities.version != profile.capabilities.version
                        || entry.credential_revoked =>
                {
                    return Err(HarnessConnectionError::InvalidScope(
                        "Connection changed during the test. Test it again.".into(),
                    ));
                }
                Some(entry) if ok || policy.allow_metered_tool_probe => {
                    if matches!(
                        outcome.status,
                        ProbeStatus::TextVerified | ProbeStatus::ToolsVerified
                    ) {
                        state
                            .pending
                            .recheck(entry, &model_id, &outcome.model_details);
                    }
                    entry.record_probe(
                        &model_id,
                        ok,
                        policy.allow_metered_tool_probe,
                        outcome.verification_state,
                        outcome.capabilities,
                    );
                    let cloned = entry.clone();
                    self.save_state(&state)?;
                    cloned
                }
                Some(entry) => entry.clone(),
                None => return Err(HarnessConnectionError::NotFound(profile.profile_id.clone())),
            }
        };
        self.refresh_has_credential(&mut updated);

        let (verification, capabilities) = updated.model_proof(&model_id);
        Ok(ProfileConnectionTestResult {
            model_id,
            verification,
            capabilities,
            profile: updated,
            status,
            error,
            final_request_url: outcome.final_request_url,
            models_probe_url: outcome.models_probe_url,
            metered_tokens_sent: outcome.metered_tokens_sent,
            discovered_models: outcome.discovered_models,
            model_details: outcome.model_details,
            manual_model_fallback: outcome.manual_model_fallback,
        })
    }

    pub fn set_scope_selection(
        &self,
        scope: EffectiveScope,
        profile_id: Option<String>,
        model_override: Option<String>,
    ) -> Result<Option<EffectiveModelSelection>, HarnessConnectionError> {
        let normalized = scope.normalized()?;
        let key = normalized.storage_key();
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        match profile_id {
            Some(raw_id) => {
                let pid = raw_id.trim();
                let Some(profile) = state.profiles.get(pid) else {
                    return Err(HarnessConnectionError::NotFound(raw_id));
                };
                let cleaned = match model_override {
                    Some(raw) => {
                        let t = raw.trim();
                        if t.is_empty() || t.chars().any(char::is_control) {
                            return Err(HarnessConnectionError::InvalidModelId(
                                "model_override must be non-empty without control characters"
                                    .into(),
                            ));
                        }
                        if !profile.allows_model(t) {
                            return Err(HarnessConnectionError::InvalidModelId(
                                "Choose an enabled model for this profile.".into(),
                            ));
                        }
                        Some(t.to_owned())
                    }
                    None => None,
                };
                state.selections.insert(
                    key,
                    ScopeModelSelection {
                        profile_id: pid.to_owned(),
                        model_override: cleaned,
                    },
                );
            }
            None => {
                if model_override.is_some() {
                    return Err(HarnessConnectionError::InvalidModelId(
                        "model_override requires a profile_id".into(),
                    ));
                }
                state.selections.remove(&key);
            }
        }
        self.save_state(&state)?;
        Ok(resolve_from_state(&state, &normalized))
    }

    pub fn resolve_effective_selection(
        &self,
        scope: &EffectiveScope,
    ) -> Result<Option<EffectiveModelSelection>, HarnessConnectionError> {
        let normalized = scope.normalized()?;
        Ok(resolve_from_state(&self.load_state()?, &normalized))
    }

    pub fn validate_session_binding(
        &self,
        session_profile_id: &str,
        session_revision: u64,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let profile = self.get_profile(session_profile_id)?;
        if profile.credential_revoked || profile.verification == VerificationState::Restricted {
            return Err(HarnessConnectionError::CredentialRevoked {
                profile_id: profile.profile_id,
            });
        }
        if profile.revision != session_revision {
            return Err(HarnessConnectionError::EndpointChangedRebindRequired {
                profile_id: profile.profile_id,
                session_revision,
                current_revision: profile.revision,
            });
        }
        Ok(profile)
    }

    fn lock_writes(&self) -> Result<MutexGuard<'_, ()>, HarnessConnectionError> {
        self.write_lock
            .lock()
            .map_err(|_| HarnessConnectionError::Storage("connections lock poisoned".into()))
    }
}

fn resolve_from_state(
    state: &PersistedConnectionsState,
    scope: &EffectiveScope,
) -> Option<EffectiveModelSelection> {
    for candidate in scope.inheritance_chain() {
        let Some(sel) = state.selections.get(&candidate.storage_key()) else {
            continue;
        };
        let Some(p) = state.profiles.get(&sel.profile_id) else {
            if matches!(candidate, EffectiveScope::ScheduledTask { .. }) {
                return None;
            }
            continue;
        };
        let model_id = sel
            .model_override
            .clone()
            .unwrap_or_else(|| p.model_id.clone());
        let (verification, capabilities) = p.model_proof(&model_id);
        return Some(EffectiveModelSelection {
            source_scope: candidate,
            profile_id: p.profile_id.clone(),
            profile_name: p.name.clone(),
            protocol: p.protocol,
            normalized_route: p.normalized_route.clone(),
            model_id,
            revision: p.revision,
            verification,
            tools_permitted: capabilities.tools_verified(verification),
            capabilities,
        });
    }
    None
}
