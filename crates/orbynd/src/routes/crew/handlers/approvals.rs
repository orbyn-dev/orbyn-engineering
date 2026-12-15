use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use orbyn_contracts as wire;
use orbyn_core::CoreError;

use crate::http::{ApiJson, ApiResult, AppState, QueryMap};

use super::{number, page};

/// The header the person's grant nonce comes in: what the desktop app handed the page after the person clicked Approve.
const CONFIRM_HEADER: &str = "x-orbyn-confirm";

/// The approval ledger: `task`, `kind`, `limit`, `offset`.
pub(in crate::routes::crew) async fn approvals(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_log(
        query.0.get("task").map(String::as_str),
        query.0.get("kind").map(String::as_str),
        page(&query)?,
    )?))
}

pub(in crate::routes::crew) async fn stops(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_tripwires()?))
}

/// The commands Autopilot holds for the person, newest first.
pub(in crate::routes::crew) async fn held(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_held()?))
}

pub(in crate::routes::crew) async fn second_engine_notices(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let before = query
        .0
        .get("before")
        .map(|value| {
            value
                .parse::<i64>()
                .map_err(|_| CoreError::Invalid("that notice cursor is not valid".into()))
        })
        .transpose()?;
    Ok(Json(
        state
            .core
            .autopilot_second_engine_notices(before, number(&query, "limit")?)
            .await?,
    ))
}

pub(in crate::routes::crew) async fn dismiss_second_engine_notice(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<impl IntoResponse> {
    state.core.autopilot_dismiss_second_engine_notice(id)?;
    Ok(Json(serde_json::json!({ "dismissed": true })))
}

pub(in crate::routes::crew) async fn approve_once(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    let nonce = headers
        .get(CONFIRM_HEADER)
        .and_then(|value| value.to_str().ok());
    Ok(Json(state.core.autopilot_approve_once(&id, nonce).await?))
}

pub(in crate::routes::crew) async fn deny_held(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_deny_held(&id)?))
}

pub(in crate::routes::crew) async fn dismiss_held(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.autopilot_dismiss_held(&id)?))
}

/// The blast-radius guard's two lists, on this device.
pub(in crate::routes::crew) async fn guard_targets(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.guard_targets()?))
}

/// What the guard says about a command (`command`, and `thread` for a worker's worktree): read-only, nothing runs.
pub(in crate::routes::crew) async fn guard_test(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let command = query
        .0
        .get("command")
        .ok_or_else(|| CoreError::Invalid("command is required".into()))?;
    Ok(Json(
        state
            .core
            .guard_test(command, query.0.get("thread").map(String::as_str))
            .await?,
    ))
}

/// Adding a `safe` target loosens the guard: it needs the same grant approving once does, in `x-orbyn-confirm`.
pub(in crate::routes::crew) async fn guard_add(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<wire::GuardTargetAdd>,
) -> ApiResult<impl IntoResponse> {
    let nonce = headers
        .get(CONFIRM_HEADER)
        .and_then(|value| value.to_str().ok());
    Ok(Json(state.core.guard_target_add(&body, nonce)?))
}

/// Removing a `prod` target loosens the guard: it needs the same grant, in `x-orbyn-confirm`.
pub(in crate::routes::crew) async fn guard_remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    let nonce = headers
        .get(CONFIRM_HEADER)
        .and_then(|value| value.to_str().ok());
    Ok(Json(state.core.guard_target_remove(&id, nonce)?))
}
