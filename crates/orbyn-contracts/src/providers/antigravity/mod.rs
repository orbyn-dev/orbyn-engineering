//! Antigravity (`agy`) authentication, managed runtime status, and configuration contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Authentication mode for an isolated Antigravity profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../../../web/src/generated/")]
pub enum AntigravityAuthMethod {
    #[default]
    OauthPersonal,
    OauthBusiness,
    GeminiApiKey,
    AgentPlatform,
}

wire_enum! {
#[derive(Default)]
/// Phase of an in-flight or completed Antigravity OAuth login flow.
pub enum AntigravityAuthPhase {
    #[default]
    Idle,
    Starting,
    Waiting,
    Verifying,
    Succeeded,
    Failed,
    Cancelled,
}
}

wire_enum! {
/// Where the active Antigravity CLI executable is resolved from.
pub enum AntigravityRuntimeSource {
    Path,
    Managed,
    None,
}
}

wire! {
#[derive(Default)]
/// Live status of the browser-based OAuth login subprocess.
pub struct AntigravityAuthFlow {
    pub phase: AntigravityAuthPhase,
    pub authorization_url: Option<String>,
    pub message: Option<String>,
}
}

wire! {
/// Resolved Antigravity CLI binary and managed fallback runtime status.
pub struct AntigravityRuntimeStatus {
    pub installed: bool,
    pub source: AntigravityRuntimeSource,
    pub version: Option<String>,
    pub path: Option<String>,
    pub managed_installed: bool,
    pub managed_version: Option<String>,
}
}

wire! {
/// Non-secret status for an Antigravity provider instance (`GET /api/engines/antigravity/status`).
pub struct AntigravityStatus {
    pub instance_id: String,
    pub auth_method: AntigravityAuthMethod,
    pub signed_in: bool,
    pub gcp_project: Option<String>,
    pub gcp_location: Option<String>,
    pub gemini_key_saved: bool,
    pub vertex_key_saved: bool,
    pub auth_flow: AntigravityAuthFlow,
    pub runtime: AntigravityRuntimeStatus,
}
}

/// Request body for `PUT /api/engines/antigravity/config`. `Debug` never prints `api_key`.
#[derive(Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct AntigravityConfigUpdate {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub instance_id: Option<String>,
    pub auth_method: AntigravityAuthMethod,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub gcp_project: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub gcp_location: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub api_key: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub clear_api_key: Option<bool>,
}

impl std::fmt::Debug for AntigravityConfigUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AntigravityConfigUpdate")
            .field("instance_id", &self.instance_id)
            .field("auth_method", &self.auth_method)
            .field("gcp_project", &self.gcp_project)
            .field("gcp_location", &self.gcp_location)
            .field("has_api_key", &self.api_key.is_some())
            .field("clear_api_key", &self.clear_api_key)
            .finish()
    }
}

wire! {
#[derive(Default)]
/// Request body for `POST /api/engines/antigravity/auth/start`.
pub struct AntigravityAuthStart {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub instance_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub auth_method: Option<AntigravityAuthMethod>,
}
}

/// Request body for `POST /api/engines/antigravity/auth/submit`. `Debug` never prints `code_or_url`.
#[derive(Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct AntigravityAuthSubmit {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub instance_id: Option<String>,
    pub code_or_url: String,
}

impl std::fmt::Debug for AntigravityAuthSubmit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AntigravityAuthSubmit")
            .field("instance_id", &self.instance_id)
            .field("has_code_or_url", &!self.code_or_url.trim().is_empty())
            .finish()
    }
}

wire! {
#[derive(Default)]
/// Optional instance selector for Antigravity actions (`cancel`, `logout`, runtime operations).
pub struct AntigravityInstanceBody {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub instance_id: Option<String>,
}
}
