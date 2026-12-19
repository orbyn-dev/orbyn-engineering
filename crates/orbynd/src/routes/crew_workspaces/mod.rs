//! Thin HTTP transport for Independent Crew Workspaces, Role Grants, and Browser Takeover.
//! Registered behind Crew Preview. `GET` is Local; all mutations are Person + `local_only`.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;
use orbyn_core::CoreError;

use crate::http::{ApiJson, ApiResult, AppState};

#[cfg(test)]
mod tests;

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/workspaces", get(state))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/projects/{id}/workspaces/grants",
            post(create_grant),
        )
        .route(
            "/api/crew/projects/{id}/workspaces/grants/{grant_id}",
            delete(revoke_grant),
        )
        .route(
            "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover",
            post(take_control).delete(release_control),
        )
        .route(
            "/api/crew/projects/{id}/workspaces/{workspace_id}/takeover/heartbeat",
            post(heartbeat_control),
        )
        .route(
            "/api/crew/projects/{id}/workspaces/{workspace_id}",
            delete(teardown_workspace),
        )
}

async fn state(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::CrewWorkspacesState>> {
    Ok(Json(state.core.crew_workspaces_state(&project)?))
}

async fn create_grant(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::CreateRoleGrantRequest>,
) -> ApiResult<Json<wire::CrewRoleGrant>> {
    Ok(Json(
        state
            .core
            .grant_role_app_access(&project, input, "person", None)?,
    ))
}

async fn revoke_grant(
    State(state): State<AppState>,
    Path((project, grant_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewRoleGrant>> {
    Ok(Json(state.core.revoke_role_grant(&project, &grant_id)?))
}

async fn take_control(
    State(state): State<AppState>,
    Path((project, workspace_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::TakeControlRequest>,
) -> ApiResult<Json<wire::TakeControlResponse>> {
    Ok(Json(state.core.crew_take_workspace_control(
        &project,
        &workspace_id,
        &input.viewer_id,
    )?))
}

async fn release_control(
    State(state): State<AppState>,
    Path((project, workspace_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult<Json<wire::BrowserTakeoverStatus>> {
    let lease_id = if body.is_empty() {
        None
    } else {
        let req: wire::ReleaseControlRequest = serde_json::from_slice(&body)
            .map_err(|e| CoreError::Invalid(format!("invalid release request: {e}")))?;
        req.lease_id
    };
    Ok(Json(state.core.crew_release_workspace_control(
        &project,
        &workspace_id,
        lease_id.as_deref(),
    )?))
}

async fn heartbeat_control(
    State(state): State<AppState>,
    Path((project, workspace_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ReleaseControlRequest>,
) -> ApiResult<Json<wire::BrowserTakeoverStatus>> {
    let lease_id = input
        .lease_id
        .ok_or_else(|| CoreError::Invalid("leaseId is required.".into()))?;
    Ok(Json(state.core.crew_heartbeat_workspace_control(
        &project,
        &workspace_id,
        &lease_id,
    )?))
}

async fn teardown_workspace(
    State(state): State<AppState>,
    Path((project, workspace_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewRoleWorkspace>> {
    Ok(Json(state.core.teardown_role_workspace(
        &project,
        &workspace_id,
        true,
    )?))
}
