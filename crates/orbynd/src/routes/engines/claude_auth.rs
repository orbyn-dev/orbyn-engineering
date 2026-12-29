//! Claude Option B in-app sign-in, per-instance keychain router tokens, and MCP OAuth routes.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use orbyn_core::agents::driver::claude::account::{auth, mcp_oauth};
use orbyn_core::credentials::CredentialError;
use serde::Deserialize;
use serde_json::json;

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let router_token_writes = Router::new()
        .route(
            "/api/engines/{id}/router-token",
            put(save_router_token).delete(remove_router_token),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only));

    Router::new()
        .route("/api/engines/{id}/auth/login", post(start_login))
        .route("/api/engines/{id}/auth/code", post(submit_code))
        .route("/api/engines/{id}/auth/status", get(login_status))
        .route("/api/engines/{id}/auth/cancel", post(cancel_login))
        .route("/api/engines/{id}/auth/logout", post(logout))
        .route("/api/engines/{id}/router-token", get(router_token_saved))
        .route(
            "/api/engines/{id}/mcp/{server}/auth/start",
            post(mcp_auth_start),
        )
        .route(
            "/api/engines/{id}/mcp/{server}/auth/callback",
            post(mcp_auth_callback),
        )
        .route(
            "/api/engines/{id}/mcp/{server}/reconnect",
            post(mcp_reconnect),
        )
        .merge(router_token_writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

#[derive(Deserialize)]
struct LoginRequest {
    #[serde(default = "default_method")]
    method: String,
}

fn default_method() -> String {
    "claudeai".into()
}

#[derive(Deserialize)]
struct SubmitCodeRequest {
    flow_id: String,
    code: String,
}

#[derive(Deserialize)]
struct FlowIdRequest {
    flow_id: String,
}

#[derive(Deserialize)]
struct RouterTokenRequest {
    token: String,
}

#[derive(Deserialize)]
struct McpCallbackRequest {
    callback_url: String,
}

fn refuse_credential(error: CredentialError) -> ApiFailure {
    let (status, code, message) = match error {
        CredentialError::UnknownEngine => (
            StatusCode::NOT_FOUND,
            "not_found",
            "This engine does not keep a router token.",
        ),
        CredentialError::Off => (
            StatusCode::CONFLICT,
            "opt_in_off",
            "Keeping a token for this engine is off.",
        ),
        CredentialError::InvalidKey => (
            StatusCode::BAD_REQUEST,
            "invalid_key",
            "The token is empty, too long or has a space or line break.",
        ),
        CredentialError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_unavailable",
            "There is no usable keychain on this computer.",
        ),
        CredentialError::Blocked => (
            StatusCode::CONFLICT,
            "keychain_blocked",
            "The keychain refused for now. Unlock it and try again.",
        ),
        CredentialError::AccessDenied => (
            StatusCode::CONFLICT,
            "keychain_access_denied",
            orbyn_core::credentials::KEYCHAIN_ACCESS_DENIED_MESSAGE,
        ),
        CredentialError::Failed => (
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_failed",
            "The keychain could not be used. Try again.",
        ),
    };
    ApiFailure::new(status, code, message)
}

async fn blocking_cred<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CredentialError> + Send + 'static,
) -> ApiResult<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result.map_err(refuse_credential),
        Err(_) => Err(refuse_credential(CredentialError::Failed)),
    }
}

/// Runs a keychain-touching Core call off the async thread. Binding refusals carry their own
/// status and code through `CoreError`.
pub(super) async fn blocking_core<T: Send + 'static>(
    work: impl FnOnce() -> orbyn_core::Result<T> + Send + 'static,
) -> ApiResult<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(ApiFailure::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "keychain_failed",
            "The keychain could not be used. Try again.",
        )),
    }
}

async fn start_login(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<LoginRequest>,
) -> ApiResult<impl IntoResponse> {
    let (binary, config_dir, _) = state.core.engines.claude_instance_config(&id)?;
    let status = state
        .claude_auth
        .start_login(
            &id,
            &binary,
            &body.method,
            config_dir.as_deref(),
            state.remote,
        )
        .await?;
    Ok(Json(status))
}

async fn submit_code(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<SubmitCodeRequest>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    state
        .claude_auth
        .submit_code(&id, &body.flow_id, &body.code)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn login_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    let flow_id = query
        .get("flow_id")
        .map(String::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            ApiFailure::new(
                StatusCode::BAD_REQUEST,
                "invalid_input",
                "`flow_id` query parameter is required.",
            )
        })?;
    let status = state.claude_auth.status(&id, flow_id)?;
    Ok(Json(status))
}

async fn cancel_login(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<FlowIdRequest>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    state.claude_auth.cancel(&id, &body.flow_id)?;
    Ok(Json(json!({ "ok": true })))
}

async fn logout(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let (binary, config_dir, _) = state.core.engines.claude_instance_config(&id)?;
    auth::logout(&binary, config_dir.as_deref()).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn router_token_saved(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    let core = state.core.clone();
    let saved = blocking_cred(move || core.claude_router_token_saved(&id)).await?;
    Ok(Json(json!({ "saved": saved })))
}

async fn save_router_token(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<RouterTokenRequest>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    let core = state.core.clone();
    let token = body.token;
    blocking_core(move || core.save_claude_router_token(&id, &token)).await?;
    Ok(Json(json!({ "saved": true })))
}

async fn remove_router_token(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    let core = state.core.clone();
    blocking_core(move || core.remove_claude_router_token(&id)).await?;
    Ok(Json(json!({ "saved": false })))
}

async fn mcp_auth_start(
    State(state): State<AppState>,
    Path((id, server)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    let driver = state.core.engines.driver(&id)?;
    let result = mcp_oauth::mcp_authenticate(driver.as_ref(), &server).await?;
    Ok(Json(result))
}

async fn mcp_auth_callback(
    State(state): State<AppState>,
    Path((id, server)): Path<(String, String)>,
    ApiJson(body): ApiJson<McpCallbackRequest>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    let driver = state.core.engines.driver(&id)?;
    let result =
        mcp_oauth::mcp_oauth_callback_url(driver.as_ref(), &server, &body.callback_url).await?;
    Ok(Json(result))
}

async fn mcp_reconnect(
    State(state): State<AppState>,
    Path((id, server)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    let _ = state.core.engines.claude_instance_config(&id)?;
    let driver = state.core.engines.driver(&id)?;
    mcp_oauth::mcp_reconnect(driver.as_ref(), &server).await?;
    Ok(Json(json!({ "ok": true })))
}
