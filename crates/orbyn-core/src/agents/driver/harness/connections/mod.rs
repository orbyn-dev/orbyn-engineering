//! Persistent harness provider profiles, destination-bound revocation,
//! session revision pinning, and effective inherited model resolution.

mod types;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use orbyn_harness::{
    CustomEndpointSpec, VerificationState, resolve_custom_endpoint, validate_extra_headers,
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::credentials::HarnessCredentialResolver;
use crate::agents::driver::harness::custom_probe::{
    ProbePolicy, ProbeStatus, probe_custom_endpoint_at_revision,
};
use crate::store::Store;

pub use types::{
    EffectiveModelSelection, EffectiveScope, HarnessConnectionError, ManagedProviderProfile,
    ProfileConnectionTestResult, ScopeModelSelection, UpsertProfileSpec,
};

const STORAGE_KEY: &str = "harness_connections:state";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedConnectionsState {
    #[serde(default)]
    profiles: BTreeMap<String, ManagedProviderProfile>,
    #[serde(default)]
    selections: BTreeMap<String, ScopeModelSelection>,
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

    pub fn list_profiles(&self) -> Result<Vec<ManagedProviderProfile>, HarnessConnectionError> {
        Ok(self.load_state()?.profiles.into_values().collect())
    }

    pub fn get_profile(
        &self,
        profile_id: &str,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        self.load_state()?
            .profiles
            .get(profile_id.trim())
            .cloned()
            .ok_or_else(|| HarnessConnectionError::NotFound(profile_id.to_owned()))
    }

    /// Creates or updates a profile, rejecting case-insensitive duplicate names
    /// across distinct IDs and bumping `revision` when the endpoint changes.
    pub fn upsert_profile(
        &self,
        spec: UpsertProfileSpec,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let custom_spec = CustomEndpointSpec {
            profile_id: spec.profile_id.clone(),
            name: spec.name.clone(),
            protocol: spec.protocol,
            url_mode: spec.url_mode,
            endpoint_url: spec.endpoint_url.clone(),
            auth_mode: spec.auth_mode,
            credential_ref: spec.credential_ref.clone(),
            model_id: spec.model_id.clone(),
            explicit_local_trust: spec.explicit_local_trust,
            extra_headers: spec.extra_headers.clone(),
        };
        let (resolved, preview) = resolve_custom_endpoint(&custom_spec)?;
        let extra_headers = validate_extra_headers(&spec.extra_headers)?;

        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;

        let name_key = resolved.name.to_ascii_lowercase();
        if let Some(other) = state.profiles.values().find(|p| {
            p.profile_id != resolved.profile_id && p.name.to_ascii_lowercase() == name_key
        }) {
            return Err(HarnessConnectionError::DuplicateName {
                name: resolved.name,
                existing_profile_id: other.profile_id.clone(),
            });
        }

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
            model_id: resolved.model_id.clone(),
            allowed_models: vec![resolved.model_id.clone()],
            extra_headers,
            verification: VerificationState::Configured,
            capabilities: preview.capabilities.to_snapshot(spec.max_context_tokens),
            endpoint_capabilities: preview.capabilities,
            tools_permitted: false,
            revision: 1,
        };

        if let Some(prev) = state.profiles.get(&resolved.profile_id) {
            let endpoint_changed = prev.normalized_route != managed.normalized_route
                || prev.protocol != managed.protocol
                || prev.url_mode != managed.url_mode
                || prev.auth_mode != managed.auth_mode
                || prev.explicit_local_trust != managed.explicit_local_trust;
            let cred_changed = prev.credential_ref != managed.credential_ref;
            if endpoint_changed || cred_changed {
                managed.revision = prev.revision.saturating_add(1);
                managed.capabilities.max_context_tokens = spec
                    .max_context_tokens
                    .or(prev.capabilities.max_context_tokens);
                managed.capabilities.version = prev.capabilities.version.saturating_add(1);
                managed.credential_revoked = if cred_changed {
                    false
                } else {
                    prev.credential_revoked
                };
            } else {
                let probe_inputs_changed = prev.model_id != managed.model_id
                    || prev.extra_headers != managed.extra_headers;
                managed.revision = prev.revision;
                managed.capabilities = prev.capabilities.clone();
                if spec.max_context_tokens.is_some() {
                    managed.capabilities.max_context_tokens = spec.max_context_tokens;
                }
                managed.endpoint_capabilities = prev.endpoint_capabilities;
                managed.credential_revoked = prev.credential_revoked;
                managed.allowed_models = prev.allowed_models.clone();
                if !managed
                    .allowed_models
                    .iter()
                    .any(|m| m == &managed.model_id)
                {
                    managed.allowed_models.push(managed.model_id.clone());
                }
                if probe_inputs_changed {
                    managed.verification = VerificationState::Configured;
                    managed.capabilities.observed_tools = None;
                    managed.capabilities.observed_streaming = None;
                    managed.capabilities.version = prev.capabilities.version.saturating_add(1);
                } else {
                    managed.verification = prev.verification;
                }
            }
            managed.tools_permitted = managed.capabilities.tools_verified(managed.verification);
        }

        state
            .profiles
            .insert(managed.profile_id.clone(), managed.clone());
        self.save_state(&state)?;
        Ok(managed)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<(), HarnessConnectionError> {
        let trimmed = profile_id.trim();
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        if state.profiles.remove(trimmed).is_none() {
            return Err(HarnessConnectionError::NotFound(profile_id.to_owned()));
        }
        state.selections.retain(|_, sel| sel.profile_id != trimmed);
        self.save_state(&state)
    }

    pub fn revoke_profile_credential(
        &self,
        profile_id: &str,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        let entry = state
            .profiles
            .get_mut(profile_id.trim())
            .ok_or_else(|| HarnessConnectionError::NotFound(profile_id.to_owned()))?;
        entry.credential_revoked = true;
        entry.verification = VerificationState::Restricted;
        entry.capabilities.observed_tools = None;
        entry.capabilities.version = entry.capabilities.version.saturating_add(1);
        entry.tools_permitted = false;
        let updated = entry.clone();
        if let Some(cred_ref) = updated.credential_ref.as_deref() {
            self.credentials.revoke_credential(cred_ref);
        }
        self.save_state(&state)?;
        Ok(updated)
    }

    pub async fn test_profile_connection(
        &self,
        profile_id: &str,
        allow_metered_text_probe: bool,
        cancel: CancellationToken,
    ) -> Result<ProfileConnectionTestResult, HarnessConnectionError> {
        let policy = ProbePolicy {
            allow_metered_text_probe,
            allow_metered_tool_probe: false,
            timeout: None,
        };
        self.test_profile_connection_with_policy(profile_id, policy, cancel)
            .await
    }

    pub async fn test_profile_connection_with_policy(
        &self,
        profile_id: &str,
        policy: ProbePolicy,
        cancel: CancellationToken,
    ) -> Result<ProfileConnectionTestResult, HarnessConnectionError> {
        let profile = self.get_profile(profile_id)?;
        let start_rev = profile.revision;
        if profile.credential_revoked || profile.verification == VerificationState::Restricted {
            return Ok(ProfileConnectionTestResult {
                final_request_url: profile.normalized_route.clone(),
                models_probe_url: None,
                metered_tokens_sent: false,
                discovered_models: Vec::new(),
                manual_model_fallback: true,
                verification: VerificationState::Restricted,
                capabilities: profile.capabilities.clone(),
                profile,
                status: "failed".to_owned(),
                error: Some("credential has been revoked".to_owned()),
            });
        }

        let spec = profile.to_custom_endpoint_spec();
        let outcome = probe_custom_endpoint_at_revision(
            &spec,
            start_rev,
            self.credentials.as_ref(),
            &policy,
            cancel,
        )
        .await?;
        let (status, error, ok) = match &outcome.status {
            ProbeStatus::Reachable => ("reachable".to_owned(), None, true),
            ProbeStatus::TextVerified => ("text_verified".to_owned(), None, true),
            ProbeStatus::ToolsVerified => ("tools_verified".to_owned(), None, true),
            ProbeStatus::Unsupported => ("unsupported".to_owned(), None, false),
            ProbeStatus::Failed(msg) => ("failed".to_owned(), Some(msg.clone()), false),
        };

        let updated = {
            let _guard = self.lock_writes()?;
            let mut state = self.load_state()?;
            match state.profiles.get_mut(&profile.profile_id) {
                Some(entry) if ok && entry.revision == start_rev && !entry.credential_revoked => {
                    let next_ver = entry.capabilities.version.saturating_add(1);
                    entry.verification = outcome.verification_state;
                    entry.endpoint_capabilities = outcome.capabilities;
                    entry.capabilities =
                        outcome.to_capability_snapshot(entry.capabilities.max_context_tokens);
                    entry.capabilities.version = next_ver;
                    entry.tools_permitted = entry.capabilities.tools_verified(entry.verification);
                    let mut models: BTreeSet<String> =
                        entry.allowed_models.iter().cloned().collect();
                    models.insert(entry.model_id.clone());
                    models.extend(outcome.discovered_models.iter().cloned());
                    entry.allowed_models = models.into_iter().collect();
                    let cloned = entry.clone();
                    self.save_state(&state)?;
                    cloned
                }
                Some(entry) => entry.clone(),
                None => profile,
            }
        };

        Ok(ProfileConnectionTestResult {
            verification: updated.verification,
            capabilities: updated.capabilities.clone(),
            profile: updated,
            status,
            error,
            final_request_url: outcome.final_request_url,
            models_probe_url: outcome.models_probe_url,
            metered_tokens_sent: outcome.metered_tokens_sent,
            discovered_models: outcome.discovered_models,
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
                if !state.profiles.contains_key(pid) {
                    return Err(HarnessConnectionError::NotFound(raw_id));
                }
                let cleaned = match model_override {
                    Some(raw) => {
                        let t = raw.trim();
                        if t.is_empty() || t.chars().any(char::is_control) {
                            return Err(HarnessConnectionError::InvalidModelId(
                                "model_override must be non-empty without control characters"
                                    .into(),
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

    fn load_state(&self) -> Result<PersistedConnectionsState, HarnessConnectionError> {
        match self
            .store
            .setting(STORAGE_KEY)
            .map_err(|e| HarnessConnectionError::Storage(e.to_string()))?
        {
            Some(json) => serde_json::from_str(&json)
                .map_err(|e| HarnessConnectionError::Storage(e.to_string())),
            None => Ok(PersistedConnectionsState::default()),
        }
    }

    fn save_state(&self, state: &PersistedConnectionsState) -> Result<(), HarnessConnectionError> {
        let json = serde_json::to_string(state)
            .map_err(|e| HarnessConnectionError::Storage(e.to_string()))?;
        self.store
            .set_setting(STORAGE_KEY, &json)
            .map_err(|e| HarnessConnectionError::Storage(e.to_string()))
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
            continue;
        };
        return Some(EffectiveModelSelection {
            source_scope: candidate,
            profile_id: p.profile_id.clone(),
            profile_name: p.name.clone(),
            protocol: p.protocol,
            normalized_route: p.normalized_route.clone(),
            model_id: sel
                .model_override
                .clone()
                .unwrap_or_else(|| p.model_id.clone()),
            revision: p.revision,
            verification: p.verification,
            tools_permitted: p.tools_permitted,
            capabilities: p.capabilities.clone(),
        });
    }
    None
}
