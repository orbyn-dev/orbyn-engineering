//! Durable state for Independent Crew Workspaces and Expiring Role Grants.
//! Every mutation verifies project trust and writes an append-only audit row BEFORE mutating.
//! Credentials are NEVER stored in SQLite; only expiring scoped grant metadata is persisted.

use std::collections::HashSet;

use orbyn_contracts::{
    CrewRoleGrant, CrewRoleWorkspace, RoleGrantScope, RoleWorkspaceStatus, WorkspaceRole,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{AuditRecord, Store, ensure_live, insert_audit, project_row};
use crate::error::{CoreError, Result};
use crate::util::parse_time;

const MAX_GRANTS_PER_PROJECT: usize = 500;
const MAX_WORKSPACES_PER_PROJECT: usize = 500;

fn check_trusted(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
    let owner = tx
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(tx, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

fn check_trusted_conn(conn: &Connection, project_id: &str) -> Result<()> {
    let owner = conn
        .query_row(
            "SELECT * FROM projects WHERE id = ?1",
            [project_id],
            project_row,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("project".into()))?;
    ensure_live(conn, &owner)?;
    if !owner.trusted {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

fn audit(
    tx: &Transaction<'_>,
    project_id: &str,
    action: &str,
    actor: &str,
    run_id: Option<String>,
    detail: serde_json::Value,
) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: format!("crew.workspaces.{action}"),
            target: project_id.to_owned(),
            decision: None,
            source: "crew".into(),
            thread_id: None,
            run_id,
            detail,
        },
    )?;
    Ok(())
}

fn grant_from_row(row: &rusqlite::Row<'_>) -> Result<CrewRoleGrant> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let role_raw: String = row.get(2)?;
    let app_id: String = row.get(3)?;
    let scope_raw: String = row.get(4)?;
    let expires_at: String = row.get(5)?;
    let revoked_at: Option<String> = row.get(6)?;
    let granted_by: String = row.get(7)?;
    let created_at: String = row.get(8)?;

    let role = WorkspaceRole::parse_str(&role_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid workspace role: {role_raw}")))?;
    let scope = RoleGrantScope::parse_str(&scope_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid role grant scope: {scope_raw}")))?;

    Ok(CrewRoleGrant {
        id,
        project_id,
        role,
        app_id,
        scope,
        expires_at,
        revoked_at,
        granted_by,
        created_at,
    })
}

fn workspace_from_row(row: &rusqlite::Row<'_>) -> Result<CrewRoleWorkspace> {
    let id: String = row.get(0)?;
    let project_id: String = row.get(1)?;
    let run_id: String = row.get(2)?;
    let role_raw: String = row.get(3)?;
    let worktree_path: Option<String> = row.get(4)?;
    let browser_profile_id: Option<String> = row.get(5)?;
    let isolated_db_path: Option<String> = row.get(6)?;
    let ephemeral_port_raw: Option<i64> = row.get(7)?;
    let memory_budget_raw: i64 = row.get(8)?;
    let status_raw: String = row.get(9)?;
    let created_at: String = row.get(10)?;
    let torn_down_at: Option<String> = row.get(11)?;

    let role = WorkspaceRole::parse_str(&role_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid workspace role: {role_raw}")))?;
    let status = RoleWorkspaceStatus::parse_str(&status_raw)
        .ok_or_else(|| CoreError::Internal(format!("invalid workspace status: {status_raw}")))?;
    let ephemeral_port = match ephemeral_port_raw {
        Some(p) => Some(
            u16::try_from(p)
                .map_err(|_| CoreError::Internal(format!("invalid ephemeral port: {p}")))?,
        ),
        None => None,
    };
    let memory_budget_mb = u32::try_from(memory_budget_raw).map_err(|_| {
        CoreError::Internal(format!("invalid memory_budget_mb: {memory_budget_raw}"))
    })?;

    Ok(CrewRoleWorkspace {
        id,
        project_id,
        run_id,
        role,
        worktree_path,
        browser_profile_id,
        isolated_db_path,
        ephemeral_port,
        memory_budget_mb,
        status,
        created_at,
        torn_down_at,
    })
}

fn is_not_expired(expires_at: &str, now_ts: &str) -> bool {
    match (parse_time(expires_at), parse_time(now_ts)) {
        (Some(exp), Some(now)) => exp > now,
        _ => expires_at > now_ts,
    }
}

impl Store {
    pub fn insert_role_grant(&self, grant: &CrewRoleGrant) -> Result<CrewRoleGrant> {
        self.commit(|tx, _| {
            check_trusted(tx, &grant.project_id)?;

            audit(
                tx,
                &grant.project_id,
                "role_grant_created",
                &grant.granted_by,
                None,
                json!({
                    "grant_id": grant.id,
                    "role": grant.role.as_str(),
                    "app_id": grant.app_id,
                    "scope": grant.scope.as_str(),
                    "expires_at": grant.expires_at,
                }),
            )?;

            tx.execute(
                "INSERT INTO crew_role_grants \
                 (id, project_id, role, app_id, scope, expires_at, revoked_at, granted_by, \
                  created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    grant.id,
                    grant.project_id,
                    grant.role.as_str(),
                    grant.app_id,
                    grant.scope.as_str(),
                    grant.expires_at,
                    grant.revoked_at,
                    grant.granted_by,
                    grant.created_at,
                ],
            )?;
            Ok(grant.clone())
        })
    }

    pub fn list_role_grants(&self, project_id: &str) -> Result<Vec<CrewRoleGrant>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, role, app_id, scope, expires_at, revoked_at, granted_by, \
             created_at \
             FROM crew_role_grants \
             WHERE project_id = ?1 \
             ORDER BY created_at DESC, id ASC \
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![project_id, MAX_GRANTS_PER_PROJECT as i64], |row| {
                Ok(grant_from_row(row))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().collect()
    }

    pub fn active_role_grants_for(
        &self,
        project_id: &str,
        role: WorkspaceRole,
        app_id: &str,
        now_ts: &str,
    ) -> Result<Vec<CrewRoleGrant>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, role, app_id, scope, expires_at, revoked_at, granted_by, \
             created_at \
             FROM crew_role_grants \
             WHERE project_id = ?1 AND role = ?2 AND app_id = ?3 AND revoked_at IS NULL \
             ORDER BY expires_at DESC \
             LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(
                params![
                    project_id,
                    role.as_str(),
                    app_id,
                    MAX_GRANTS_PER_PROJECT as i64
                ],
                |row| Ok(grant_from_row(row)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut active = Vec::new();
        for item in rows {
            let grant = item?;
            if is_not_expired(&grant.expires_at, now_ts) {
                active.push(grant);
            }
        }
        Ok(active)
    }

    pub fn revoke_role_grant(
        &self,
        project_id: &str,
        grant_id: &str,
        revoked_at: &str,
    ) -> Result<CrewRoleGrant> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let mut grant = tx
                .query_row(
                    "SELECT id, project_id, role, app_id, scope, expires_at, revoked_at, \
                     granted_by, created_at \
                     FROM crew_role_grants \
                     WHERE project_id = ?1 AND id = ?2",
                    params![project_id, grant_id],
                    |row| Ok(grant_from_row(row)),
                )
                .optional()?
                .transpose()?
                .ok_or_else(|| CoreError::NotFound("role grant".into()))?;

            if grant.revoked_at.is_none() {
                audit(
                    tx,
                    project_id,
                    "role_grant_revoked",
                    "person",
                    None,
                    json!({
                        "grant_id": grant.id,
                        "role": grant.role.as_str(),
                        "app_id": grant.app_id,
                        "scope": grant.scope.as_str(),
                    }),
                )?;
                tx.execute(
                    "UPDATE crew_role_grants SET revoked_at = ?1 WHERE id = ?2",
                    params![revoked_at, grant.id],
                )?;
                grant.revoked_at = Some(revoked_at.to_owned());
            }
            Ok(grant)
        })
    }

    pub fn revoke_role_grants_for_role(
        &self,
        project_id: &str,
        role: WorkspaceRole,
        revoked_at: &str,
        reason: &str,
    ) -> Result<usize> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let active_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM crew_role_grants \
                 WHERE project_id = ?1 AND role = ?2 AND revoked_at IS NULL",
                params![project_id, role.as_str()],
                |row| row.get(0),
            )?;

            if active_count == 0 {
                return Ok(0);
            }

            audit(
                tx,
                project_id,
                "role_grants_revoked_for_role",
                "system",
                None,
                json!({
                    "role": role.as_str(),
                    "count": active_count,
                    "reason": reason,
                }),
            )?;

            let updated = tx.execute(
                "UPDATE crew_role_grants SET revoked_at = ?1 \
                 WHERE project_id = ?2 AND role = ?3 AND revoked_at IS NULL",
                params![revoked_at, project_id, role.as_str()],
            )?;
            Ok(updated)
        })
    }

    pub fn revoke_all_role_grants_for_project(
        &self,
        project_id: &str,
        revoked_at: &str,
        reason: &str,
    ) -> Result<usize> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let active_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM crew_role_grants \
                 WHERE project_id = ?1 AND revoked_at IS NULL",
                [project_id],
                |row| row.get(0),
            )?;

            if active_count == 0 {
                return Ok(0);
            }

            audit(
                tx,
                project_id,
                "role_grants_revoked_all",
                "system",
                None,
                json!({
                    "count": active_count,
                    "reason": reason,
                }),
            )?;

            let updated = tx.execute(
                "UPDATE crew_role_grants SET revoked_at = ?1 \
                 WHERE project_id = ?2 AND revoked_at IS NULL",
                params![revoked_at, project_id],
            )?;
            Ok(updated)
        })
    }

    pub fn insert_role_workspace(
        &self,
        workspace: &CrewRoleWorkspace,
    ) -> Result<CrewRoleWorkspace> {
        self.commit(|tx, _| {
            check_trusted(tx, &workspace.project_id)?;

            audit(
                tx,
                &workspace.project_id,
                "provisioned",
                "system",
                Some(workspace.run_id.clone()),
                json!({
                    "workspace_id": workspace.id,
                    "role": workspace.role.as_str(),
                    "ephemeral_port": workspace.ephemeral_port,
                    "memory_budget_mb": workspace.memory_budget_mb,
                }),
            )?;

            tx.execute(
                "INSERT INTO crew_role_workspaces \
                 (id, project_id, run_id, role, worktree_path, browser_profile_id, \
                  isolated_db_path, ephemeral_port, memory_budget_mb, status, created_at, \
                  torn_down_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    workspace.id,
                    workspace.project_id,
                    workspace.run_id,
                    workspace.role.as_str(),
                    workspace.worktree_path,
                    workspace.browser_profile_id,
                    workspace.isolated_db_path,
                    workspace.ephemeral_port.map(i64::from),
                    i64::from(workspace.memory_budget_mb),
                    workspace.status.as_str(),
                    workspace.created_at,
                    workspace.torn_down_at,
                ],
            )?;
            Ok(workspace.clone())
        })
    }

    pub fn get_role_workspace(
        &self,
        project_id: &str,
        workspace_id: &str,
    ) -> Result<CrewRoleWorkspace> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        conn.query_row(
            "SELECT id, project_id, run_id, role, worktree_path, browser_profile_id, \
             isolated_db_path, ephemeral_port, memory_budget_mb, status, created_at, torn_down_at \
             FROM crew_role_workspaces \
             WHERE project_id = ?1 AND id = ?2",
            params![project_id, workspace_id],
            |row| Ok(workspace_from_row(row)),
        )
        .optional()?
        .transpose()?
        .ok_or_else(|| CoreError::NotFound("role workspace".into()))
    }

    pub fn list_role_workspaces(&self, project_id: &str) -> Result<Vec<CrewRoleWorkspace>> {
        let conn = self.reader();
        check_trusted_conn(&conn, project_id)?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, run_id, role, worktree_path, browser_profile_id, \
             isolated_db_path, ephemeral_port, memory_budget_mb, status, created_at, torn_down_at \
             FROM crew_role_workspaces \
             WHERE project_id = ?1 \
             ORDER BY created_at DESC, id ASC \
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(
                params![project_id, MAX_WORKSPACES_PER_PROJECT as i64],
                |row| Ok(workspace_from_row(row)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().collect()
    }

    pub fn update_role_workspace_status(
        &self,
        project_id: &str,
        workspace_id: &str,
        status: RoleWorkspaceStatus,
        torn_down_at: Option<&str>,
        actor: &str,
    ) -> Result<CrewRoleWorkspace> {
        self.commit(|tx, _| {
            check_trusted(tx, project_id)?;

            let mut ws = tx
                .query_row(
                    "SELECT id, project_id, run_id, role, worktree_path, browser_profile_id, \
                     isolated_db_path, ephemeral_port, memory_budget_mb, status, created_at, \
                     torn_down_at \
                     FROM crew_role_workspaces \
                     WHERE project_id = ?1 AND id = ?2",
                    params![project_id, workspace_id],
                    |row| Ok(workspace_from_row(row)),
                )
                .optional()?
                .transpose()?
                .ok_or_else(|| CoreError::NotFound("role workspace".into()))?;

            if ws.status == RoleWorkspaceStatus::TornDown && status != RoleWorkspaceStatus::TornDown
            {
                return Err(CoreError::WorkspaceRefused("workspace_torn_down".into()));
            }

            audit(
                tx,
                project_id,
                "status_changed",
                actor,
                Some(ws.run_id.clone()),
                json!({
                    "workspace_id": ws.id,
                    "from": ws.status.as_str(),
                    "to": status.as_str(),
                }),
            )?;

            let next_torn_down = torn_down_at
                .map(str::to_owned)
                .or_else(|| ws.torn_down_at.clone());
            let updated = if status == RoleWorkspaceStatus::TornDown {
                tx.execute(
                    "UPDATE crew_role_workspaces SET status = ?1, torn_down_at = ?2 \
                     WHERE id = ?3",
                    params![status.as_str(), next_torn_down, ws.id],
                )?
            } else {
                tx.execute(
                    "UPDATE crew_role_workspaces SET status = ?1, torn_down_at = ?2 \
                     WHERE id = ?3 AND status != 'torn_down'",
                    params![status.as_str(), next_torn_down, ws.id],
                )?
            };
            if updated == 0 {
                return Err(CoreError::WorkspaceRefused("workspace_torn_down".into()));
            }

            ws.status = status;
            ws.torn_down_at = next_torn_down;
            Ok(ws)
        })
    }

    pub fn active_ephemeral_ports(&self) -> Result<HashSet<u16>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT ephemeral_port FROM crew_role_workspaces \
             WHERE status != 'torn_down' AND ephemeral_port IS NOT NULL \
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([MAX_WORKSPACES_PER_PROJECT as i64], |row| {
                row.get::<_, i64>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut ports = HashSet::with_capacity(rows.len());
        for p in rows {
            if let Ok(port) = u16::try_from(p) {
                ports.insert(port);
            }
        }
        Ok(ports)
    }
}
