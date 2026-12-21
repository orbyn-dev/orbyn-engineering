//! Data types and error definitions for Scoped Worker Workspace Leases (#4436).

use std::path::{Component, Path, PathBuf};

use orbyn_contracts::{SessionWorkspaceLease, SessionWorkspaceMode};
use sha2::{Digest, Sha256};

use crate::util::{canonicalize, parse_time};

const MAX_SEGMENT_CHARS: usize = 128;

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
    #[error("workspace lease {workspace_id} is already active")]
    LeaseAlreadyActive { workspace_id: String },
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

pub(super) fn require_non_empty(value: &str, field: &str) -> Result<String, WorkspaceLeaseError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} must not be empty"
        )));
    }
    Ok(trimmed.to_owned())
}

pub(super) fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub(super) fn sanitize_path_segment(
    value: &str,
    field: &str,
) -> Result<String, WorkspaceLeaseError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} must be a valid path segment"
        )));
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.chars().any(|c| c.is_control())
        || is_windows_reserved_name(trimmed)
    {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} contains forbidden path traversal, control, or reserved characters"
        )));
    }
    let mapped: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let needs_hash = mapped != trimmed || mapped.len() > MAX_SEGMENT_CHARS;
    let sanitized = if needs_hash {
        let digest = Sha256::digest(trimmed.as_bytes());
        let suffix = format!(
            "{:02x}{:02x}{:02x}{:02x}",
            digest[0], digest[1], digest[2], digest[3]
        );
        let max_prefix = MAX_SEGMENT_CHARS.saturating_sub(suffix.len() + 1);
        let prefix: String = mapped.chars().take(max_prefix).collect();
        format!("{prefix}-{suffix}")
    } else {
        mapped
    };
    if sanitized.is_empty()
        || sanitized == "."
        || sanitized == ".."
        || is_windows_reserved_name(&sanitized)
    {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} produced an invalid path segment"
        )));
    }
    Ok(sanitized)
}

pub(super) fn paths_equivalent(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (canonicalize(a), canonicalize(b)) {
        return ca == cb;
    }
    lexical_normalize(a) == lexical_normalize(b)
}

pub(super) fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.push(Component::ParentDir);
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub(super) fn is_strictly_under(root: &Path, candidate: &Path) -> bool {
    let norm_root = lexical_normalize(root);
    let norm_cand = lexical_normalize(candidate);
    let Ok(rel) = norm_cand.strip_prefix(&norm_root) else {
        return false;
    };
    !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_)))
}

pub(super) fn browser_workspace_dir(
    root: &Path,
    safe_project: &str,
    safe_goal: &str,
    safe_worker: &str,
    safe_workspace: &str,
    generation: u64,
) -> Result<PathBuf, WorkspaceLeaseError> {
    let dir = root
        .join(safe_project)
        .join(safe_goal)
        .join(safe_worker)
        .join(safe_workspace)
        .join(format!("gen-{generation}"));
    let rel = dir.strip_prefix(root).map_err(|_| {
        WorkspaceLeaseError::Invalid("workspace path escapes crew-workspaces root".into())
    })?;
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(WorkspaceLeaseError::Invalid(
            "workspace path must contain only normal path segments".into(),
        ));
    }
    Ok(dir)
}

pub(super) fn cleanup_ephemeral_dirs(
    root: &Path,
    profile_dir: Option<&Path>,
    downloads_dir: Option<&Path>,
) -> bool {
    let mut cleaned = false;
    let mut gen_parent: Option<PathBuf> = None;

    for dir in [profile_dir, downloads_dir].into_iter().flatten() {
        if is_strictly_under(root, dir) && dir.exists() {
            if gen_parent.is_none() {
                gen_parent = dir.parent().map(Path::to_path_buf);
            }
            if std::fs::remove_dir_all(dir).is_ok() {
                cleaned = true;
            }
        }
    }
    if let Some(parent) = gen_parent
        && is_strictly_under(root, &parent)
    {
        let _ = std::fs::remove_dir(&parent);
    }
    cleaned
}

pub(super) fn worker_generation_key(project_id: &str, worker_id: &str) -> String {
    format!("{}:{}", project_id, worker_id.to_ascii_lowercase())
}
