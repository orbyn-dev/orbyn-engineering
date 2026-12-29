//! Types for persistent harness provider profiles and inherited model resolution.

use std::collections::BTreeMap;
use std::fmt;

use orbyn_harness::{
    AuthMode, CapabilitySnapshot, CustomEndpointCapabilities, CustomEndpointError,
    CustomEndpointSpec, EndpointUrlMode, ProviderProtocol, VerificationState,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::agents::driver::harness::credentials::{CredentialStatus, RedactedSecret};

/// Errors returned by [`super::HarnessConnectionsManager`]. Never carries secrets.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum HarnessConnectionError {
    #[error("harness profile '{0}' not found")]
    NotFound(String),
    #[error("harness profile name '{name}' is already used by profile '{existing_profile_id}'")]
    DuplicateName {
        name: String,
        existing_profile_id: String,
    },
    #[error(transparent)]
    InvalidEndpoint(#[from] CustomEndpointError),
    #[error("invalid model id: {0}")]
    InvalidModelId(String),
    #[error("invalid scope: {0}")]
    InvalidScope(String),
    #[error("invalid credential: {0}")]
    InvalidCredential(String),
    #[error("Check the local Harness auth.json file and its permissions, then retry.")]
    LocalCredentialStore,
    #[error(
        "The profile change was saved. An old API key may remain in auth.json. Refresh the provider list before taking further action."
    )]
    LocalCredentialCleanup,
    #[error(
        "The profile was not changed. Orbyn could not confirm the new key was saved to disk. Check the data folder and retry."
    )]
    LocalCredentialSync,
    #[error("there is no usable keychain on this computer")]
    CredentialUnavailable,
    #[error("the keychain refused for now; unlock it and try again")]
    CredentialBlocked,
    #[error("{}", crate::credentials::KEYCHAIN_ACCESS_DENIED_MESSAGE)]
    KeychainAccessDenied,
    #[error("the keychain could not be used; try again")]
    CredentialStoreFailed,
    #[error("credential for harness profile '{profile_id}' has been revoked")]
    CredentialRevoked { profile_id: String },
    #[error(
        "endpoint changed for harness profile '{profile_id}' (session revision {session_revision}, current revision {current_revision}); rebind required"
    )]
    EndpointChangedRebindRequired {
        profile_id: String,
        session_revision: u64,
        current_revision: u64,
    },
    #[error("harness connections storage error: {0}")]
    Storage(String),
}

fn default_url_mode() -> EndpointUrlMode {
    EndpointUrlMode::BaseUrl
}

#[derive(Clone, Serialize, Deserialize)]
pub struct UpsertProfileSpec {
    pub profile_id: String,
    pub name: String,
    pub protocol: ProviderProtocol,
    #[serde(default = "default_url_mode")]
    pub url_mode: EndpointUrlMode,
    pub endpoint_url: String,
    pub auth_mode: AuthMode,
    #[serde(default)]
    pub credential_ref: Option<String>,
    /// Optional write-only API key saved in the private service profile under
    /// `harness:{profile_id}/API_KEY`. Skipped in serialization, redacted in `Debug`,
    /// and zeroized on drop.
    #[serde(default, skip_serializing)]
    pub api_key: Option<RedactedSecret>,
    pub model_id: String,
    /// Optional curated subset of enabled models exposed in the catalog.
    /// `model_id` is always ensured to be included.
    #[serde(default)]
    pub allowed_models: Option<Vec<String>>,
    #[serde(default)]
    pub model_settings: Option<BTreeMap<String, super::HarnessModelSettings>>,
    #[serde(default)]
    pub clear_context_limit: bool,
    #[serde(default)]
    pub explicit_local_trust: bool,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub max_context_tokens: Option<u64>,
}

impl fmt::Debug for UpsertProfileSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpsertProfileSpec")
            .field("profile_id", &self.profile_id)
            .field("name", &self.name)
            .field("protocol", &self.protocol)
            .field("url_mode", &self.url_mode)
            .field("endpoint_url", &self.endpoint_url)
            .field("auth_mode", &self.auth_mode)
            .field("credential_ref", &self.credential_ref)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("model_id", &self.model_id)
            .field("allowed_models", &self.allowed_models)
            .field("explicit_local_trust", &self.explicit_local_trust)
            .field("extra_headers", &self.extra_headers)
            .field("max_context_tokens", &self.max_context_tokens)
            .finish()
    }
}

/// Request specification for free pre-save `GET /models` discovery (zero metered tokens,
/// zero persistence). `api_key` is always redacted in `Debug` and zeroized on drop.
#[derive(Clone, Debug, Deserialize)]
pub struct DiscoverModelsSpec {
    pub protocol: ProviderProtocol,
    #[serde(default = "default_url_mode")]
    pub url_mode: EndpointUrlMode,
    pub endpoint_url: String,
    pub auth_mode: AuthMode,
    #[serde(default)]
    pub api_key: Option<RedactedSecret>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub credential_ref: Option<String>,
    #[serde(default)]
    pub explicit_local_trust: bool,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
}

/// Sanitized, persisted direct provider profile metadata. Never contains raw secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedProviderProfile {
    pub profile_id: String,
    pub name: String,
    pub protocol: ProviderProtocol,
    pub url_mode: EndpointUrlMode,
    pub endpoint_url: String,
    pub normalized_route: String,
    pub is_local_loopback: bool,
    pub explicit_local_trust: bool,
    pub auth_mode: AuthMode,
    pub credential_ref: Option<String>,
    pub credential_revoked: bool,
    /// Safe read-only boolean: `true` only when `auth_mode` requires a key,
    /// `!credential_revoked`, and a bound credential exists in the secret store.
    #[serde(default)]
    pub has_credential: bool,
    #[serde(default = "pre_local_store")]
    pub credential_status: CredentialStatus,
    #[serde(default)]
    pub legacy_key_possible: bool,
    pub model_id: String,
    pub allowed_models: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_settings: BTreeMap<String, super::HarnessModelSettings>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_evidence: BTreeMap<String, super::ModelEvidence>,
    #[serde(default)]
    pub(in crate::agents::driver::harness) probe_generation: String,
    pub extra_headers: BTreeMap<String, String>,
    pub verification: VerificationState,
    pub capabilities: CapabilitySnapshot,
    pub endpoint_capabilities: CustomEndpointCapabilities,
    pub tools_permitted: bool,
    pub revision: u64,
}

// Only canonical, non-revoked records qualify. load_state checks ownership.
fn pre_local_store() -> CredentialStatus {
    CredentialStatus::Legacy
}

impl ManagedProviderProfile {
    pub(crate) fn allows_model(&self, id: &str) -> bool {
        !id.trim().is_empty()
            && if self.allowed_models.is_empty() {
                self.model_id == id
            } else {
                self.allowed_models.iter().any(|model| model == id)
            }
    }

    /// Returns `true` when this profile can currently serve requests (not revoked
    /// or restricted, and backed by a bound credential when `auth_mode` requires one).
    pub fn is_usable(&self) -> bool {
        if self.credential_revoked || self.verification == VerificationState::Restricted {
            return false;
        }
        match self.auth_mode {
            AuthMode::NoneLocalTrusted => true,
            AuthMode::BearerKey | AuthMode::AnthropicApiKey => self.has_credential,
        }
    }

    pub(super) fn to_custom_endpoint_spec(&self) -> CustomEndpointSpec {
        CustomEndpointSpec {
            profile_id: self.profile_id.clone(),
            name: self.name.clone(),
            protocol: self.protocol,
            url_mode: self.url_mode,
            endpoint_url: self.endpoint_url.clone(),
            auth_mode: self.auth_mode,
            credential_ref: self.credential_ref.clone(),
            model_id: self.model_id.clone(),
            explicit_local_trust: self.explicit_local_trust,
            extra_headers: self.extra_headers.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EffectiveScope {
    Global,
    Project {
        project_id: String,
    },
    ScheduledTask {
        project_id: String,
        schedule_id: String,
    },
    CrewWorker {
        project_id: String,
        worker_preset: String,
    },
}

impl EffectiveScope {
    pub(super) fn normalized(&self) -> Result<Self, HarnessConnectionError> {
        match self {
            Self::Global => Ok(Self::Global),
            Self::Project { project_id } => Ok(Self::Project {
                project_id: validate_scope_part("project_id", project_id)?,
            }),
            Self::ScheduledTask {
                project_id,
                schedule_id,
            } => Ok(Self::ScheduledTask {
                project_id: validate_scope_part("project_id", project_id)?,
                schedule_id: validate_scope_part("schedule_id", schedule_id)?,
            }),
            Self::CrewWorker {
                project_id,
                worker_preset,
            } => Ok(Self::CrewWorker {
                project_id: validate_scope_part("project_id", project_id)?,
                worker_preset: validate_scope_part("worker_preset", worker_preset)?,
            }),
        }
    }

    pub(super) fn storage_key(&self) -> String {
        match self {
            Self::Global => "global".to_owned(),
            Self::Project { project_id } => format!("project:{project_id}"),
            Self::ScheduledTask {
                project_id,
                schedule_id,
            } => format!("schedule:{project_id}:{schedule_id}"),
            Self::CrewWorker {
                project_id,
                worker_preset,
            } => format!("crew_worker:{project_id}:{worker_preset}"),
        }
    }

    pub(super) fn inheritance_chain(&self) -> Vec<Self> {
        match self {
            Self::Global => vec![Self::Global],
            Self::Project { .. } => vec![self.clone(), Self::Global],
            Self::ScheduledTask { project_id, .. } | Self::CrewWorker { project_id, .. } => vec![
                self.clone(),
                Self::Project {
                    project_id: project_id.clone(),
                },
                Self::Global,
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeModelSelection {
    pub profile_id: String,
    #[serde(default)]
    pub model_override: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveModelSelection {
    pub source_scope: EffectiveScope,
    pub profile_id: String,
    pub profile_name: String,
    pub protocol: ProviderProtocol,
    pub normalized_route: String,
    pub model_id: String,
    pub revision: u64,
    pub verification: VerificationState,
    pub tools_permitted: bool,
    pub capabilities: CapabilitySnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileConnectionTestResult {
    pub model_id: String,
    pub profile: ManagedProviderProfile,
    pub status: String,
    pub error: Option<String>,
    pub final_request_url: String,
    pub models_probe_url: Option<String>,
    pub metered_tokens_sent: bool,
    pub discovered_models: Vec<String>,
    #[serde(default)]
    pub model_details: Vec<orbyn_harness::HarnessModelDetails>,
    pub manual_model_fallback: bool,
    pub verification: VerificationState,
    pub capabilities: CapabilitySnapshot,
}

fn validate_scope_part(field: &str, value: &str) -> Result<String, HarnessConnectionError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) || trimmed.contains(':') {
        return Err(HarnessConnectionError::InvalidScope(format!(
            "{field} must be non-empty without ':' or control characters"
        )));
    }
    Ok(trimmed.to_owned())
}
