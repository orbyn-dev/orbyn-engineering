//! Data types and error definitions for Scoped Worker Workspace Leases (#4436).

use std::path::PathBuf;

use orbyn_contracts::{SessionWorkspaceLease, SessionWorkspaceMode};

use crate::util::parse_time;

/// Lifecycle state of a scoped worker workspace lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceLeaseState {
    Active,
    Paused,
    Released,
    Failed,
}

/// Capabilities currently granted to a worker workspace lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceCapabilities {
    pub can_view: bool,
    pub can_request_control: bool,
    pub can_act: bool,
    pub can_stop: bool,
}

impl WorkspaceCapabilities {
    /// Full capabilities granted to an active lease.
    pub const fn full() -> Self {
        Self {
            can_view: true,
            can_request_control: true,
            can_act: true,
            can_stop: true,
        }
    }

    /// Capabilities retained while a worker is paused: viewing and stopping remain allowed.
    pub const fn paused() -> Self {
        Self {
            can_view: true,
            can_request_control: false,
            can_act: false,
            can_stop: true,
        }
    }

    /// All capabilities revoked (released or failed).
    pub const fn none() -> Self {
        Self {
            can_view: false,
            can_request_control: false,
            can_act: false,
            can_stop: false,
        }
    }

    pub const fn allows(&self, capability: WorkspaceCapability) -> bool {
        match capability {
            WorkspaceCapability::View => self.can_view,
            WorkspaceCapability::RequestControl => self.can_request_control,
            WorkspaceCapability::Act => self.can_act,
            WorkspaceCapability::Stop => self.can_stop,
        }
    }
}

/// Individual capability checked at dispatch time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceCapability {
    View,
    RequestControl,
    Act,
    Stop,
}

impl WorkspaceCapability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::RequestControl => "request_control",
            Self::Act => "act",
            Self::Stop => "stop",
        }
    }
}

/// Active or historical lease record for one isolated worker workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerWorkspaceLease {
    pub workspace_id: String,
    pub project_id: String,
    pub goal_id: String,
    pub task_id: String,
    pub attempt_number: u32,
    pub worker_id: String,
    pub mode: SessionWorkspaceMode,
    pub generation: u64,
    pub expires_at: String,
    pub policy_revision: String,
    pub checkout: Option<PathBuf>,
    pub profile_dir: Option<PathBuf>,
    pub downloads_dir: Option<PathBuf>,
    pub preview_tab_id: Option<String>,
    pub capabilities: WorkspaceCapabilities,
    pub state: WorkspaceLeaseState,
}

impl WorkerWorkspaceLease {
    /// Projects this lease to the wire `SessionWorkspaceLease` contract.
    pub fn to_session_lease(&self) -> SessionWorkspaceLease {
        SessionWorkspaceLease {
            workspace_id: self.workspace_id.clone(),
            mode: self.mode,
            generation: self.generation,
            checkout: self
                .checkout
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            profile_id: self
                .profile_dir
                .as_ref()
                .map(|_| format!("crew-bp-{}", self.workspace_id)),
            preview_tab_id: self.preview_tab_id.clone(),
            expires_at: Some(self.expires_at.clone()),
            policy_revision: Some(self.policy_revision.clone()),
        }
    }

    pub(super) fn is_live(&self) -> bool {
        matches!(
            self.state,
            WorkspaceLeaseState::Active | WorkspaceLeaseState::Paused
        )
    }

    pub(super) fn is_expired_at(&self, now_secs: i64) -> bool {
        parse_expiry_unix(&self.expires_at).is_none_or(|exp| now_secs >= exp)
    }
}

/// Request to acquire an isolated worker workspace lease.
#[derive(Clone, Debug)]
pub struct AcquireWorkspaceLease {
    pub workspace_id: Option<String>,
    pub project_id: String,
    pub goal_id: String,
    pub task_id: String,
    pub attempt_number: u32,
    pub worker_id: String,
    pub mode: SessionWorkspaceMode,
    pub parent_cwd: Option<PathBuf>,
    pub checkout: Option<PathBuf>,
    pub preview_tab_id: Option<String>,
    pub expires_at: String,
    pub policy_revision: String,
}

/// Receipt returned when a workspace lease is released or reconciled after a crash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseReceipt {
    pub workspace_id: String,
    pub generation: u64,
    pub cleaned_profile: bool,
}

/// Errors produced by [`super::lease_manager::WorkerWorkspaceLeaseManager`].
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceLeaseError {
    #[error("personal desktop mode is forbidden in the parallel worker pool")]
    PersonalDesktopForbidden,
    #[error("shared parent checkout is forbidden for isolated code workspaces")]
    SharedCheckoutForbidden,
    #[error("worker workspace capacity exhausted ({active}/{limit})")]
    CapacityExhausted { active: usize, limit: usize },
    #[error("workspace project mismatch: expected {expected}, got {actual}")]
    ProjectMismatch { expected: String, actual: String },
    #[error("stale workspace lease generation: expected {expected}, got {actual}")]
    StaleGeneration { expected: u64, actual: u64 },
    #[error("workspace lease not found: {0}")]
    LeaseNotFound(String),
    #[error("workspace lease {workspace_id} is not active (state: {state:?})")]
    LeaseInactive {
        workspace_id: String,
        state: WorkspaceLeaseState,
    },
    #[error("workspace lease {workspace_id} has expired")]
    LeaseExpired { workspace_id: String },
    #[error("workspace lease {workspace_id} denies capability {capability}")]
    CapabilityDenied {
        workspace_id: String,
        capability: &'static str,
    },
    #[error("invalid workspace lease parameter: {0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub(super) fn parse_expiry_unix(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    parse_time(trimmed).or_else(|| trimmed.parse::<i64>().ok())
}
