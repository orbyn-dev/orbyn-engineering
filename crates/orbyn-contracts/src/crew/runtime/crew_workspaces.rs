//! Independent Crew Workspaces, Expiring Role Grants, and Browser Human Takeover wire types.
//! Role grants fail closed (unset = denied), expire automatically, and never expose credentials.
//! Public takeover snapshots (`BrowserTakeoverStatus`) never leak opaque lease IDs.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum WorkspaceRole {
    Frontend,
    Backend,
    Designer,
    Qa,
    Reviewer,
    Delivery,
}
}

impl WorkspaceRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Frontend => "frontend",
            Self::Backend => "backend",
            Self::Designer => "designer",
            Self::Qa => "qa",
            Self::Reviewer => "reviewer",
            Self::Delivery => "delivery",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "frontend" => Some(Self::Frontend),
            "backend" => Some(Self::Backend),
            "designer" => Some(Self::Designer),
            "qa" => Some(Self::Qa),
            "reviewer" => Some(Self::Reviewer),
            "delivery" => Some(Self::Delivery),
            _ => None,
        }
    }
}

wire_enum! {
pub enum RoleGrantScope {
    Read,
    Write,
    DeployPreview,
}
}

impl RoleGrantScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::DeployPreview => "deploy_preview",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "read" => Some(Self::Read),
            "write" => Some(Self::Write),
            "deploy_preview" => Some(Self::DeployPreview),
            _ => None,
        }
    }
}

wire_enum! {
pub enum RoleWorkspaceStatus {
    Active,
    PausedForTakeover,
    TornDown,
}
}

impl RoleWorkspaceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::PausedForTakeover => "paused_for_takeover",
            Self::TornDown => "torn_down",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "paused_for_takeover" => Some(Self::PausedForTakeover),
            "torn_down" => Some(Self::TornDown),
            _ => None,
        }
    }
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRoleGrant {
    pub id: String,
    pub project_id: String,
    pub role: WorkspaceRole,
    pub app_id: String,
    pub scope: RoleGrantScope,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revoked_at: Option<String>,
    pub granted_by: String,
    pub created_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRoleGrantRequest {
    pub role: WorkspaceRole,
    pub app_id: String,
    pub scope: RoleGrantScope,
    pub ttl_secs: u64,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewRoleWorkspace {
    pub id: String,
    pub project_id: String,
    pub run_id: String,
    pub role: WorkspaceRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub browser_profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub isolated_db_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ephemeral_port: Option<u16>,
    pub memory_budget_mb: u32,
    pub status: RoleWorkspaceStatus,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub torn_down_at: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProvisionRoleWorkspaceRequest {
    pub run_id: String,
    pub role: WorkspaceRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub memory_budget_mb: Option<u32>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct BrowserTakeoverStatus {
    pub workspace_id: String,
    pub active: bool,
    pub epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub viewer_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_heartbeat_ms: Option<u64>,
    pub secret_in_dom: bool,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TakeControlRequest {
    pub viewer_id: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct TakeControlResponse {
    pub status: BrowserTakeoverStatus,
    pub lease_id: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseControlRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lease_id: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CrewWorkspacesState {
    pub project_id: String,
    pub workspaces: Vec<CrewRoleWorkspace>,
    pub grants: Vec<CrewRoleGrant>,
    pub takeovers: Vec<BrowserTakeoverStatus>,
}
}
