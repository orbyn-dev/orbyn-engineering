//! Types for persistent harness provider profiles and inherited model resolution.

use std::collections::BTreeMap;

use orbyn_harness::{
    AuthMode, CapabilitySnapshot, CustomEndpointCapabilities, CustomEndpointError,
    CustomEndpointSpec, EndpointUrlMode, ProviderProtocol, VerificationState,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    pub model_id: String,
    #[serde(default)]
    pub explicit_local_trust: bool,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub max_context_tokens: Option<u64>,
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
    pub model_id: String,
    pub allowed_models: Vec<String>,
    pub extra_headers: BTreeMap<String, String>,
    pub verification: VerificationState,
    pub capabilities: CapabilitySnapshot,
    pub endpoint_capabilities: CustomEndpointCapabilities,
    pub tools_permitted: bool,
    pub revision: u64,
}

impl ManagedProviderProfile {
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
    pub profile: ManagedProviderProfile,
    pub status: String,
    pub error: Option<String>,
    pub final_request_url: String,
    pub models_probe_url: Option<String>,
    pub metered_tokens_sent: bool,
    pub discovered_models: Vec<String>,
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
