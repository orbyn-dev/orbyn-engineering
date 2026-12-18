//! Fail-closed expiring role grants for Independent Crew Workspaces.
//!
//! Security invariants:
//! - Unset = denied (`check_role_app_access` returns `false` unless an active, unrevoked,
//!   non-expired grant matches the exact `(project_id, role, app_id, scope)`).
//! - `WorkspaceRole::Reviewer` is strictly read-only and is ALWAYS denied `Write` and
//!   `DeployPreview`, both at grant creation time and at check time.
//! - `WorkspaceRole::Delivery` requires an explicit `DeployPreview` grant for preview deploys.
//! - Credentials are NEVER persisted in SQLite or exposed to model context.

use orbyn_contracts::{CreateRoleGrantRequest, CrewRoleGrant, RoleGrantScope, WorkspaceRole};
use serde_json::json;

use crate::app::Core;
use crate::crew::guard::find_secret;
use crate::error::{CoreError, Result};
use crate::util::{format_unix, new_id, now, parse_time, unix_now};

const MAX_APP_ID_CHARS: usize = 128;
const MAX_GRANT_TTL_SECS: u64 = 86_400; // 24 hours max; grants always expire.

fn validate_app_id(app_id: &str) -> Result<String> {
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Invalid("appId cannot be empty.".into()));
    }
    if trimmed.chars().count() > MAX_APP_ID_CHARS {
        return Err(CoreError::Invalid(format!(
            "appId exceeds {MAX_APP_ID_CHARS} characters."
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(CoreError::Invalid(
            "appId contains unsupported control characters.".into(),
        ));
    }
    if find_secret(&json!(trimmed)).is_some()
        || !crate::redaction::Redactor::locked()
            .spans(trimmed)
            .is_empty()
    {
        return Err(CoreError::Invalid(
            "appId cannot contain secrets or credentials.".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

impl Core {
    /// Creates an expiring, role-scoped app access grant.
    /// Rejects `Write` / `DeployPreview` for `WorkspaceRole::Reviewer`.
    pub fn grant_role_app_access(
        &self,
        project_id: &str,
        req: CreateRoleGrantRequest,
        granted_by: &str,
        now_override: Option<&str>,
    ) -> Result<CrewRoleGrant> {
        self.workspaces_access(project_id)?;
        let app_id = validate_app_id(&req.app_id)?;
        if req.ttl_secs == 0 || req.ttl_secs > MAX_GRANT_TTL_SECS {
            return Err(CoreError::Invalid(format!(
                "ttlSecs must be between 1 and {MAX_GRANT_TTL_SECS}."
            )));
        }
        if req.role == WorkspaceRole::Reviewer
            && matches!(
                req.scope,
                RoleGrantScope::Write | RoleGrantScope::DeployPreview
            )
        {
            return Err(CoreError::Invalid(
                "Reviewer role is strictly read-only and cannot be granted write or deploy_preview scope."
                    .into(),
            ));
        }

        let (created_at, now_unix) = if let Some(ts) = now_override {
            let unix = parse_time(ts)
                .ok_or_else(|| CoreError::Invalid("timestamp must be valid RFC 3339.".into()))?;
            (ts.to_owned(), unix)
        } else {
            let unix = unix_now();
            (format_unix(unix), unix)
        };
        let expires_at = format_unix(now_unix + req.ttl_secs as i64);

        let grant = CrewRoleGrant {
            id: new_id(),
            project_id: project_id.to_owned(),
            role: req.role,
            app_id,
            scope: req.scope,
            expires_at,
            revoked_at: None,
            granted_by: granted_by.to_owned(),
            created_at,
        };
        self.store.insert_role_grant(&grant)
    }

    /// Fail-closed check for role app access.
    /// Returns `Ok(false)` when missing, expired, revoked, or prohibited by role policy.
    pub fn check_role_app_access(
        &self,
        project_id: &str,
        role: WorkspaceRole,
        app_id: &str,
        scope: RoleGrantScope,
        now_override: Option<&str>,
    ) -> Result<bool> {
        self.workspaces_access(project_id)?;
        // Defense in depth: Reviewer can NEVER write or deploy previews.
        if role == WorkspaceRole::Reviewer
            && matches!(scope, RoleGrantScope::Write | RoleGrantScope::DeployPreview)
        {
            return Ok(false);
        }
        let app_id = validate_app_id(app_id)?;
        let now_ts = match now_override {
            Some(ts) => {
                if parse_time(ts).is_none() {
                    return Err(CoreError::Invalid(
                        "timestamp must be valid RFC 3339.".into(),
                    ));
                }
                ts.to_owned()
            }
            None => now(),
        };

        let active = self
            .store
            .active_role_grants_for(project_id, role, &app_id, &now_ts)?;
        Ok(active.iter().any(|grant| grant.scope == scope))
    }

    /// Revokes a single role grant immediately (audited before mutation).
    pub fn revoke_role_grant(&self, project_id: &str, grant_id: &str) -> Result<CrewRoleGrant> {
        self.workspaces_access(project_id)?;
        let grant_id = grant_id.trim();
        if grant_id.is_empty() {
            return Err(CoreError::Invalid("grantId cannot be empty.".into()));
        }
        let revoked_at = now();
        self.store
            .revoke_role_grant(project_id, grant_id, &revoked_at)
    }

    /// Revokes all active role grants for a single `(project_id, role)` (used on single-workspace teardown).
    pub fn revoke_role_grants_for_role(
        &self,
        project_id: &str,
        role: WorkspaceRole,
        reason: &str,
    ) -> Result<usize> {
        self.workspaces_access(project_id)?;
        let revoked_at = now();
        self.store
            .revoke_role_grants_for_role(project_id, role, &revoked_at, reason)
    }

    /// Revokes all active role grants for a project (used on full project cancellation).
    pub fn revoke_all_role_grants_for_project(
        &self,
        project_id: &str,
        reason: &str,
    ) -> Result<usize> {
        self.workspaces_access(project_id)?;
        let revoked_at = now();
        self.store
            .revoke_all_role_grants_for_project(project_id, &revoked_at, reason)
    }
}
