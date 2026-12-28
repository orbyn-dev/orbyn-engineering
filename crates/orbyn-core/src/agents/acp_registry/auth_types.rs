//! Request/response types and ACP `initialize` capability parsing for Option B in-app auth.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{engine_id, fetchable, safe_name};
use crate::credentials::InstanceSecretError;
use crate::error::{CoreError, Result};

pub(super) const MAX_AUTH_METHODS: usize = 32;
pub(super) const MAX_TERMINAL_ARGS: usize = 16;
const MAX_TERMINAL_WORD: usize = 256;

/// Kind of ACP authentication method advertised by an agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcpAuthMethodKind {
    Agent,
    Terminal,
    EnvVar,
}

/// Environment variable descriptor inside an `env_var` ACP auth method.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpAuthEnvVar {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default = "default_true")]
    pub secret: bool,
    #[serde(default)]
    pub optional: bool,
}

fn default_true() -> bool {
    true
}

/// One authentication method parsed from ACP `initialize.authMethods`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpAuthMethod {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub kind: AcpAuthMethodKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vars: Vec<AcpAuthEnvVar>,
}

/// Capabilities and saved key names (never secret values) for an ACP agent's auth.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpAuthStatus {
    pub agent_id: String,
    pub methods: Vec<AcpAuthMethod>,
    pub can_logout: bool,
    pub can_configure_providers: bool,
    pub saved_secret_keys: Vec<String>,
}

/// Request body for `Core::acp_agent_auth_login`.
#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AcpAuthLoginRequest {
    EnvVar {
        #[serde(default)]
        method_id: Option<String>,
        vars: BTreeMap<String, String>,
    },
    Agent {
        method_id: String,
    },
    Terminal {
        #[serde(default)]
        method_id: Option<String>,
    },
}

impl std::fmt::Debug for AcpAuthLoginRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EnvVar { method_id, vars } => {
                let keys: Vec<&str> = vars.keys().map(String::as_str).collect();
                f.debug_struct("EnvVar")
                    .field("method_id", method_id)
                    .field("keys", &keys)
                    .finish()
            }
            Self::Agent { method_id } => f
                .debug_struct("Agent")
                .field("method_id", method_id)
                .finish(),
            Self::Terminal { method_id } => f
                .debug_struct("Terminal")
                .field("method_id", method_id)
                .finish(),
        }
    }
}

/// Response for `Core::acp_agent_auth_login`. Never carries any secret value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpAuthLoginResponse {
    pub agent_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_secret_keys: Vec<String>,
}

/// Response for `Core::acp_agent_auth_logout`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpAuthLogoutResponse {
    pub agent_id: String,
    pub logged_out: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleared_keys: Vec<String>,
}

/// Request payload for `Core::acp_agent_providers_set`.
#[derive(Clone, Deserialize)]
pub struct AcpProviderSetRequest {
    pub provider_id: String,
    #[serde(default)]
    pub config: Value,
}

impl std::fmt::Debug for AcpProviderSetRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpProviderSetRequest")
            .field("provider_id", &self.provider_id)
            .field("config", &"<redacted>")
            .finish()
    }
}

/// Request payload for `Core::acp_agent_providers_disable`.
#[derive(Clone, Debug, Deserialize)]
pub struct AcpProviderDisableRequest {
    pub provider_id: String,
}

pub(super) fn normalize_agent_id(id: &str) -> Result<(String, String)> {
    let agent_id = id.strip_prefix("acp-").unwrap_or(id);
    if !safe_name(agent_id) {
        return Err(CoreError::NotFound("agent".into()));
    }
    Ok((agent_id.to_owned(), engine_id(agent_id)))
}

fn capability_enabled(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Bool(true) | Value::Object(_)))
}

/// Parses `authMethods`, `agentCapabilities.auth.logout`, and `agentCapabilities.providers`
/// from an ACP `initialize` result payload.
pub(super) fn parse_init_capabilities(init: &Value) -> (Vec<AcpAuthMethod>, bool, bool) {
    let can_logout = capability_enabled(init.pointer("/agentCapabilities/auth/logout"));
    let can_configure_providers = capability_enabled(init.pointer("/agentCapabilities/providers"));
    let methods = init
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(MAX_AUTH_METHODS)
                .filter_map(parse_auth_method)
                .collect()
        })
        .unwrap_or_default();
    (methods, can_logout, can_configure_providers)
}

fn parse_auth_method(item: &Value) -> Option<AcpAuthMethod> {
    let id = item.get("id").and_then(Value::as_str)?.trim();
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(id)
        .to_owned();
    let description = item
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let kind = match item.get("type").and_then(Value::as_str) {
        Some("terminal") => AcpAuthMethodKind::Terminal,
        Some("env_var") => AcpAuthMethodKind::EnvVar,
        Some("agent") | None => AcpAuthMethodKind::Agent,
        Some(_) => return None,
    };
    let args = item
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(MAX_TERMINAL_ARGS)
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let vars = item
        .get("vars")
        .or_else(|| item.get("envVars"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_env_var).collect())
        .unwrap_or_default();
    Some(AcpAuthMethod {
        id: id.to_owned(),
        name,
        description,
        kind,
        args,
        vars,
    })
}

fn parse_env_var(item: &Value) -> Option<AcpAuthEnvVar> {
    let name = item.get("name").and_then(Value::as_str)?.trim();
    if name.is_empty() || name.len() > 128 {
        return None;
    }
    Some(AcpAuthEnvVar {
        name: name.to_owned(),
        label: item.get("label").and_then(Value::as_str).map(str::to_owned),
        secret: item.get("secret").and_then(Value::as_bool).unwrap_or(true),
        optional: item
            .get("optional")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

pub(super) fn safe_terminal_word(word: &str) -> bool {
    !word.is_empty()
        && word.chars().count() <= MAX_TERMINAL_WORD
        && !word
            .chars()
            .any(|c| c.is_control() || "\"'`$%!^&|<>;(){}[]*?~#".contains(c))
}

pub(super) fn extract_url_elicitation(value: &Value) -> Option<(String, Option<String>)> {
    let mode = value.get("mode").and_then(Value::as_str);
    let url = value
        .get("url")
        .or_else(|| value.get("authUrl"))
        .and_then(Value::as_str)?;
    if mode.is_some() && mode != Some("url") {
        return None;
    }
    if !fetchable(url) {
        return None;
    }
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some((url.to_owned(), message))
}

pub(super) fn map_secret_error(error: InstanceSecretError) -> CoreError {
    match error {
        InstanceSecretError::InvalidInstanceId => {
            CoreError::Invalid("Invalid ACP agent identifier.".into())
        }
        InstanceSecretError::InvalidKey => {
            CoreError::Invalid("Invalid environment variable name.".into())
        }
        InstanceSecretError::RefusedKey => {
            CoreError::Invalid("This environment variable name is not allowed.".into())
        }
        InstanceSecretError::InvalidValue => CoreError::Invalid(
            "The secret value is empty, too long, or contains a NUL byte.".into(),
        ),
        InstanceSecretError::TooManyKeys => {
            CoreError::Invalid("Too many secrets are saved for this agent.".into())
        }
        InstanceSecretError::Unavailable => {
            CoreError::EngineUnavailable("There is no usable keychain on this computer.".into())
        }
        InstanceSecretError::Blocked => CoreError::EngineUnavailable(
            "The keychain refused for now. Unlock it and try again.".into(),
        ),
        InstanceSecretError::KeychainAccessDenied => CoreError::Refused {
            status: 409,
            code: "keychain_access_denied",
            message: crate::credentials::KEYCHAIN_ACCESS_DENIED_MESSAGE.into(),
            detail: serde_json::Value::Null,
        },
        InstanceSecretError::Failed => {
            CoreError::EngineUnavailable("The keychain could not be used. Try again.".into())
        }
    }
}
