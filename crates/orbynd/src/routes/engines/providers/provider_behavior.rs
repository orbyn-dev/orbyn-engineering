//! Behavior readback, Orbyn-only account defaults and project role defaults. Reads and the
//! resolve preview are Local; writes are the person's and local to this computer.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use orbyn_contracts::{SelectionResolveRequest, SetProviderBehavior, SetRoleDefault};

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route(
            "/api/engines/{id}/behavior",
            put(set_behavior).delete(clear_behavior),
        )
        .route(
            "/api/projects/{project_id}/behavior/role-defaults/{role}",
            put(set_role_default).delete(clear_role_default),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route("/api/engines/{id}/behavior", get(read_behavior))
        .route("/api/engines/{id}/behavior/resolve", post(resolve_behavior))
        .route(
            "/api/projects/{project_id}/behavior/role-defaults",
            get(read_role_defaults),
        )
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

async fn read_behavior(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let account = query.get("account").map(String::as_str);
    let project = query.get("project_id").map(String::as_str);
    let role = query.get("role").map(String::as_str);
    Ok(Json(
        state
            .core
            .provider_behavior(&id, account, project, role)
            .await?,
    ))
}

async fn resolve_behavior(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<SelectionResolveRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.resolve_provider_behavior(&id, &request).await?,
    ))
}

async fn set_behavior(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<SetProviderBehavior>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.set_provider_behavior(&id, &request).await?))
}

async fn clear_behavior(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    state
        .core
        .clear_provider_behavior(&id, query.get("account").map(String::as_str))?;
    Ok(Json(serde_json::json!({ "cleared": true })))
}

async fn read_role_defaults(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.project_role_defaults(&project_id)?))
}

async fn set_role_default(
    State(state): State<AppState>,
    Path((project_id, role)): Path<(String, String)>,
    ApiJson(request): ApiJson<SetRoleDefault>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .set_project_role_default(&project_id, &role, &request)
            .await?,
    ))
}

async fn clear_role_default(
    State(state): State<AppState>,
    Path((project_id, role)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.clear_project_role_default(&project_id, &role)?,
    ))
}

#[cfg(test)]
#[path = "provider_behavior_tests.rs"]
mod tests;
