//! Settings › Cursor / Grok Build Option B per-instance browser sign-in.
//!
//! Status is `Local`; login, logout, and cancel are `Person` + `local_only`.
//! Every error passes through `redact_errors`, and no route ever returns or logs
//! an API key or access token.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Query, State};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts::{
    CursorAuthCancelResponse, CursorAuthLoginRequest, CursorAuthLoginStart,
    CursorAuthLogoutResponse, CursorAuthStatus,
};

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route("/api/settings/cursor-auth/login", post(login))
        .route("/api/settings/cursor-auth/logout", post(logout))
        .route("/api/settings/cursor-auth/cancel", post(cancel))
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route("/api/settings/cursor-auth", get(status))
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

fn query_instance_id(query: &HashMap<String, String>) -> Option<&str> {
    query
        .get("instance_id")
        .or_else(|| query.get("instanceId"))
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

async fn status(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let status: CursorAuthStatus = state
        .core
        .cursor_auth_status(query_instance_id(&query))
        .await?;
    Ok(Json(status))
}

async fn login(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<CursorAuthLoginRequest>,
) -> ApiResult<impl IntoResponse> {
    let started: CursorAuthLoginStart = state
        .core
        .cursor_auth_login(
            body.instance_id.as_deref(),
            body.open_browser.unwrap_or(false),
        )
        .await?;
    Ok(Json(started))
}

async fn logout(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let result: CursorAuthLogoutResponse = state
        .core
        .cursor_auth_logout(query_instance_id(&query))
        .await?;
    Ok(Json(result))
}

async fn cancel(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let result: CursorAuthCancelResponse = state
        .core
        .cursor_auth_cancel(query_instance_id(&query))
        .await?;
    Ok(Json(result))
}
