//! Independent Crew Workspaces, Browser Human Takeover & Expiring Role Grants (Phase 4).
//!
//! Each role workspace receives:
//! - Isolated browser profile ID (for browser-using roles)
//! - Isolated disposable DB/temp path under `<data_dir>/crew-workspaces/<project>/<run>/<id>/`
//! - Non-colliding ephemeral port allocation
//! - Explicit role memory budget (`Reviewer` stays read-only with optional `worktree_path`)
//!
//! Teardown cleans up disposable state, drops in-memory takeover state, and revokes active
//! role grants on cancellation.

pub mod grants;
mod runtime;
pub(crate) use runtime::WorkspacePermit;
pub mod takeover;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::net::TcpListener;
use std::path::{Component, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use orbyn_contracts::{
    BrowserTakeoverStatus, CrewRoleWorkspace, CrewWorkspacesState, ProvisionRoleWorkspaceRequest,
    RoleWorkspaceStatus, TakeControlResponse, WorkspaceRole,
};

pub use takeover::{BrowserTakeoverCoordinator, TAKEOVER_SILENCE_TIMEOUT_MS};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

const MIN_MEMORY_BUDGET_MB: u32 = 128;
const MAX_MEMORY_BUDGET_MB: u32 = 16_384;
const MAX_ID_CHARS: usize = 128;
const MAX_PATH_CHARS: usize = 512;

fn default_memory_budget_mb(role: WorkspaceRole) -> u32 {
    match role {
        WorkspaceRole::Frontend | WorkspaceRole::Backend | WorkspaceRole::Qa => 2048,
        WorkspaceRole::Designer => 1536,
        WorkspaceRole::Delivery => 1024,
        WorkspaceRole::Reviewer => 512,
    }
}

fn role_needs_browser_profile(role: WorkspaceRole) -> bool {
    matches!(
        role,
        WorkspaceRole::Frontend
            | WorkspaceRole::Designer
            | WorkspaceRole::Qa
            | WorkspaceRole::Delivery
    )
}

fn allocate_ephemeral_port(used: &HashSet<u16>) -> Result<u16> {
    for _ in 0..32 {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| CoreError::Internal(format!("ephemeral port bind failed: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| CoreError::Internal(format!("ephemeral port local_addr failed: {e}")))?
            .port();
        drop(listener);
        if port > 0 && !used.contains(&port) {
            return Ok(port);
        }
    }
    Err(CoreError::Internal(
        "could not allocate a unique ephemeral port.".into(),
    ))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn validate_path_segment(value: &str, field: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if trimmed.chars().count() > MAX_ID_CHARS {
        return Err(CoreError::Invalid(format!(
            "{field} exceeds {MAX_ID_CHARS} characters."
        )));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(CoreError::Invalid(format!(
            "{field} must contain only ASCII letters, digits, '_' or '-'."
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_short_id(value: &str, field: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if trimmed.chars().count() > MAX_ID_CHARS {
        return Err(CoreError::Invalid(format!(
            "{field} exceeds {MAX_ID_CHARS} characters."
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(CoreError::Invalid(format!(
            "{field} contains unsupported control characters."
        )));
    }
    Ok(trimmed.to_owned())
}

impl Core {
    pub(crate) fn workspaces_access(&self, project_id: &str) -> Result<()> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(())
    }

    fn workspace_dir(&self, project_id: &str, run_id: &str, workspace_id: &str) -> Result<PathBuf> {
        let project_seg = validate_path_segment(project_id, "projectId")?;
        let run_seg = validate_path_segment(run_id, "runId")?;
        let ws_seg = validate_path_segment(workspace_id, "workspaceId")?;
        let root = self.config.data_dir.join("crew-workspaces");
        let dir = root.join(project_seg).join(run_seg).join(ws_seg);
        let rel = dir.strip_prefix(&root).map_err(|_| {
            CoreError::Invalid("workspace path escapes crew-workspaces root.".into())
        })?;
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(CoreError::Invalid(
                "workspace path must contain only normal path segments.".into(),
            ));
        }
        Ok(dir)
    }

    /// Provisions an isolated role workspace for `(project_id, run_id, role)`.
    pub fn provision_role_workspace(
        &self,
        project_id: &str,
        req: ProvisionRoleWorkspaceRequest,
    ) -> Result<CrewRoleWorkspace> {
        self.workspaces_access(project_id)?;
        let run_id = validate_path_segment(&req.run_id, "runId")?;
        let worktree_path = match req.worktree_path {
            Some(path) => {
                let trimmed = path.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > MAX_PATH_CHARS {
                    return Err(CoreError::Invalid(format!(
                        "worktreePath exceeds {MAX_PATH_CHARS} characters."
                    )));
                } else {
                    Some(trimmed.to_owned())
                }
            }
            None => None,
        };
        let memory_budget_mb = match req.memory_budget_mb {
            Some(mb) => {
                if !(MIN_MEMORY_BUDGET_MB..=MAX_MEMORY_BUDGET_MB).contains(&mb) {
                    return Err(CoreError::Invalid(format!(
                        "memoryBudgetMb must be between {MIN_MEMORY_BUDGET_MB} and {MAX_MEMORY_BUDGET_MB}."
                    )));
                }
                mb
            }
            None => default_memory_budget_mb(req.role),
        };

        let workspace_id = new_id();
        let (ws_dir_to_create, browser_profile_id, isolated_db_path, ephemeral_port) =
            if req.role == WorkspaceRole::Reviewer {
                // Reviewer stays strictly read-only with optional worktree_path.
                (None, None, None, None)
            } else {
                let used_ports = self.store.active_ephemeral_ports()?;
                let port = allocate_ephemeral_port(&used_ports)?;
                let ws_dir = self.workspace_dir(project_id, &run_id, &workspace_id)?;
                let db_path = ws_dir
                    .join("isolated.sqlite3")
                    .to_string_lossy()
                    .into_owned();
                let profile_id = if role_needs_browser_profile(req.role) {
                    Some(format!("crew-bp-{}-{}", req.role.as_str(), workspace_id))
                } else {
                    None
                };
                (Some(ws_dir), profile_id, Some(db_path), Some(port))
            };

        let workspace = CrewRoleWorkspace {
            id: workspace_id,
            project_id: project_id.to_owned(),
            run_id,
            role: req.role,
            worktree_path,
            browser_profile_id,
            isolated_db_path,
            ephemeral_port,
            memory_budget_mb,
            status: RoleWorkspaceStatus::Active,
            created_at: now(),
            torn_down_at: None,
        };
        let inserted = self.store.insert_role_workspace(&workspace)?;
        if let Some(ws_dir) = ws_dir_to_create
            && let Err(e) = std::fs::create_dir_all(&ws_dir)
        {
            let _ = self.store.update_role_workspace_status(
                project_id,
                &inserted.id,
                RoleWorkspaceStatus::TornDown,
                Some(&now()),
                "system",
            );
            return Err(CoreError::Internal(format!(
                "create role workspace dir failed: {e}"
            )));
        }
        Ok(inserted)
    }

    /// Tears down a role workspace, cleans up its disposable directory and in-memory
    /// takeover state, and revokes active grants for `(project_id, existing.role)` when
    /// `revoke_grants` is true.
    pub fn teardown_role_workspace(
        &self,
        project_id: &str,
        workspace_id: &str,
        revoke_grants: bool,
    ) -> Result<CrewRoleWorkspace> {
        self.teardown_role_workspace_as(project_id, workspace_id, revoke_grants, "person")
    }

    fn teardown_role_workspace_as(
        &self,
        project_id: &str,
        workspace_id: &str,
        revoke_grants: bool,
        actor: &str,
    ) -> Result<CrewRoleWorkspace> {
        self.workspaces_access(project_id)?;
        let workspace_id = validate_path_segment(workspace_id, "workspaceId")?;
        let existing = self.store.get_role_workspace(project_id, &workspace_id)?;

        let torn_down_at = now();
        let updated = self.store.update_role_workspace_status(
            project_id,
            &workspace_id,
            RoleWorkspaceStatus::TornDown,
            Some(&torn_down_at),
            actor,
        )?;

        self.detach_workspace_browser(&existing.run_id, &workspace_id);
        self.crew.takeovers.remove_workspace(&workspace_id);

        if let Ok(ws_dir) = self.workspace_dir(project_id, &existing.run_id, &existing.id)
            && ws_dir.exists()
        {
            let _ = std::fs::remove_dir_all(&ws_dir);
        }

        if revoke_grants {
            let _ = self.revoke_role_grants_for_role(
                project_id,
                existing.role,
                &format!("workspace_teardown:{workspace_id}"),
            )?;
        }

        Ok(updated)
    }

    /// Returns all workspaces, role grants, and public takeover snapshots (no `lease_id`).
    /// Reconciles any DB `paused_for_takeover` workspace whose in-memory takeover has expired
    /// (65s dead-man's switch or process restart) back to `active`.
    pub fn crew_workspaces_state(&self, project_id: &str) -> Result<CrewWorkspacesState> {
        self.workspaces_access(project_id)?;
        let mut workspaces = self.store.list_role_workspaces(project_id)?;
        let grants = self.store.list_role_grants(project_id)?;
        let ts_ms = now_ms();
        let mut takeovers = Vec::new();
        for ws in &mut workspaces {
            if ws.status == RoleWorkspaceStatus::TornDown {
                continue;
            }
            let status = self.crew.takeovers.status(&ws.id, ts_ms);
            if ws.status == RoleWorkspaceStatus::PausedForTakeover
                && !status.active
                && let Ok(reconciled) = self.store.update_role_workspace_status(
                    project_id,
                    &ws.id,
                    RoleWorkspaceStatus::Active,
                    None,
                    "system",
                )
            {
                *ws = reconciled;
            }
            takeovers.push(status);
        }
        Ok(CrewWorkspacesState {
            project_id: project_id.to_owned(),
            workspaces,
            grants,
            takeovers,
        })
    }

    /// Human takes browser control of an active role workspace.
    /// Audits and updates SQLite (`WHERE status != 'torn_down'`) BEFORE mutating in-memory state.
    pub fn crew_take_workspace_control(
        &self,
        project_id: &str,
        workspace_id: &str,
        viewer_id: &str,
    ) -> Result<TakeControlResponse> {
        self.workspaces_access(project_id)?;
        let workspace_id = validate_path_segment(workspace_id, "workspaceId")?;
        let viewer_id = validate_short_id(viewer_id, "viewerId")?;
        let _ = self.store.update_role_workspace_status(
            project_id,
            &workspace_id,
            RoleWorkspaceStatus::PausedForTakeover,
            None,
            "person",
        )?;
        let (status, lease_id) =
            self.crew
                .takeovers
                .take_control(&workspace_id, &viewer_id, now_ms());
        Ok(TakeControlResponse { status, lease_id })
    }

    /// Releases human browser control of a role workspace.
    /// Validates `lease_id` and commits audit + SQLite status BEFORE mutating in-memory state.
    pub fn crew_release_workspace_control(
        &self,
        project_id: &str,
        workspace_id: &str,
        lease_id: Option<&str>,
    ) -> Result<BrowserTakeoverStatus> {
        self.workspaces_access(project_id)?;
        let workspace_id = validate_path_segment(workspace_id, "workspaceId")?;
        let existing = self.store.get_role_workspace(project_id, &workspace_id)?;
        self.crew
            .takeovers
            .verify_release_lease(&workspace_id, lease_id)?;
        if existing.status == RoleWorkspaceStatus::PausedForTakeover {
            let _ = self.store.update_role_workspace_status(
                project_id,
                &workspace_id,
                RoleWorkspaceStatus::Active,
                None,
                "person",
            )?;
        }
        self.crew.takeovers.release_control(&workspace_id, lease_id)
    }
}
