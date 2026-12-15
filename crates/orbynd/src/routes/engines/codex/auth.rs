//! Codex authentication, logout, MCP OAuth, and managed runtime routes.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts::{CodexAuthStartRequest, CodexMcpOauthRequest};

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route("/api/engines/{id}/codex-auth/start", post(start))
        .route("/api/engines/{id}/codex-auth/cancel", post(cancel))
        .route("/api/engines/{id}/codex-auth/logout", post(logout))
        .route("/api/engines/{id}/codex-auth/mcp-oauth", post(mcp_oauth))
        .route(
            "/api/engines/{id}/codex-auth/install-managed",
            post(install_managed),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route("/api/engines/{id}/codex-auth", get(status))
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

async fn status(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.codex_auth_status(&id).await?))
}

async fn start(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<CodexAuthStartRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.codex_auth_start(&id, body).await?))
}

async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.codex_auth_cancel(&id).await?))
}

async fn logout(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.codex_auth_logout(&id).await?))
}

async fn mcp_oauth(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<CodexMcpOauthRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.codex_mcp_oauth(&id, body).await?))
}

async fn install_managed(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.codex_install_managed(&id).await?))
}
