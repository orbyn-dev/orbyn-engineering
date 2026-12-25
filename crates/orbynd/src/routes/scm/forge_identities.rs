//! Machine-local forge identity rules and project repository identity routes.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get};
use axum::{Json, Router};
use orbyn_contracts::{SetProjectForgeIdentity, UpsertForgeIdentityRule};

use super::pulls::RepoQuery;
use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/settings/forge-identities",
            get(list_rules).put(upsert_rule),
        )
        .route("/api/settings/forge-identities/{id}", delete(delete_rule))
        .route(
            "/api/projects/{id}/forge-identity",
            get(project_identity).put(set_project_identity),
        )
}

async fn list_rules(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.list_forge_identity_rules()?))
}

async fn upsert_rule(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<UpsertForgeIdentityRule>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.upsert_forge_identity_rule(&body, LOCAL_USER)?,
    ))
}

async fn delete_rule(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.core.delete_forge_identity_rule(&id, LOCAL_USER)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn project_identity(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
) -> ApiResult<impl IntoResponse> {
    let resolved =
        orbyn_core::in_repo(query.repo_id, state.core.project_forge_identity(&id)).await?;
    Ok(Json(resolved))
}

async fn set_project_identity(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoQuery>,
    ApiJson(body): ApiJson<SetProjectForgeIdentity>,
) -> ApiResult<impl IntoResponse> {
    let resolved = orbyn_core::in_repo(
        query.repo_id,
        state
            .core
            .set_project_forge_identity(&id, &body, LOCAL_USER),
    )
    .await?;
    Ok(Json(resolved))
}
