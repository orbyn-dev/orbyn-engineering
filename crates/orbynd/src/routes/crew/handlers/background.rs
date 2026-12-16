use axum::Json;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState, QueryMap};

use super::page;

/// The background crews, by name: `project`, `limit`, `offset`.
pub(in crate::routes::crew) async fn background_list(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_list(
        query.0.get("project").map(String::as_str),
        page(&query)?,
    )?))
}

pub(in crate::routes::crew) async fn background_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_get(&id)?))
}

/// A crew's runs with what each spent against its budget, newest first: `limit`, `offset`.
pub(in crate::routes::crew) async fn background_runs(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_runs(&id, page(&query)?)?))
}

/// One background run with its crew, so "Open the run" opens the run itself.
pub(in crate::routes::crew) async fn background_run_detail(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_run_detail(&run_id)?))
}

/// A watch's last check: its state, when it last checked, the exit code and reason, and the redacted tail it kept.
pub(in crate::routes::crew) async fn background_watch(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_watch(&id)?))
}

/// A watch's change history, newest first: `limit`, `offset`.
pub(in crate::routes::crew) async fn background_watch_changes(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.background_watch_changes(&id, page(&query)?)?,
    ))
}

pub(in crate::routes::crew) async fn background_create(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::BackgroundCrewCreate>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_create(&body).await?))
}

pub(in crate::routes::crew) async fn background_update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::BackgroundCrewUpdate>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_update(&id, &body).await?))
}

pub(in crate::routes::crew) async fn background_enable(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_set_enabled(&id, true)?))
}

pub(in crate::routes::crew) async fn background_disable(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_turn_off(&id).await?))
}

pub(in crate::routes::crew) async fn background_delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state.core.background_delete(&id)?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

/// The person's Run now: starts one run of an enabled background crew by hand. The core refuses what cannot start, with its
/// plain reason, and returns the run it opened.
pub(in crate::routes::crew) async fn background_run_now(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_background_run_now(&id, "user").await?))
}

/// The person's acknowledgement of one background run waiting in Review: the wait clears and the run is returned as it now
/// stands, still holding its state, its stop reason and why it waited. A run that is not waiting is refused with a plain reason.
pub(in crate::routes::crew) async fn background_acknowledge(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.background_acknowledge_review(&id)?))
}
