//! Review capacity, coverage, operating-window capacity, and pilot platform qualification (Crew Preview). Five reads,
//! Local: capacity state, coverage map, area coverage, project operating-window snapshot, and platform qualification
//! matrix. Three writes, Person, behind `local_only` and in `orbyn_core::crew::changes::STATE_CHANGING` so Autopilot's
//! N1 refuses an agent's request to them by path: a project's review-capacity settings, a task's priority and
//! `crew_started`, and a project's operating-window pause/resume toggle. Transport only: `orbyn_core::crew::capacity`
//! owns every rule. The Preview gate of [`super::crew::routes`] wraps both routers.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts as wire;
use orbyn_core::CoreError;
use serde::Deserialize;

use crate::http::{ApiJson, ApiResult, AppState, QueryMap};

pub fn reads() -> Router<AppState> {
    Router::new()
        .route("/api/crew/capacity", get(capacity))
        .route("/api/crew/capacity/coverage", get(coverage))
        .route("/api/crew/capacity/coverage/area", get(coverage_area))
        .route(
            "/api/crew/projects/{id}/window-capacity",
            get(window_capacity),
        )
        .route(
            "/api/crew/platform-qualification",
            get(platform_qualification),
        )
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/capacity/settings", post(set_settings))
        .route("/api/crew/capacity/tasks/{id}", post(set_task))
        .route(
            "/api/crew/projects/{id}/window-capacity/pause",
            post(set_window_capacity_paused),
        )
}

#[derive(Debug, Deserialize)]
struct WindowCapacityPauseInput {
    paused: bool,
    #[serde(default)]
    reason: Option<String>,
}

pub(super) fn project(query: &QueryMap) -> Result<String, CoreError> {
    query
        .0
        .get("project")
        .cloned()
        .ok_or_else(|| CoreError::Invalid("project is required".into()))
}

fn area_query(query: &QueryMap) -> Result<String, CoreError> {
    query
        .0
        .get("area")
        .cloned()
        .ok_or_else(|| CoreError::Invalid("area is required".into()))
}

fn since_query(query: &QueryMap) -> Result<i64, CoreError> {
    Ok(query
        .0
        .get("since")
        .map(|text| {
            text.parse::<i64>()
                .ok()
                .filter(|n| *n >= 0)
                .ok_or_else(|| CoreError::Invalid("since is unix seconds".into()))
        })
        .transpose()?
        .unwrap_or(0))
}

async fn capacity(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_capacity_state(&project(&query)?)?))
}

/// `since` is unix seconds; left out it is 0, every merge.
async fn coverage(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_review_coverage(
        &project(&query)?,
        since_query(&query)?,
    )?))
}

async fn coverage_area(
    State(state): State<AppState>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_capacity_coverage_area(
        &project(&query)?,
        &area_query(&query)?,
        since_query(&query)?,
    )?))
}

async fn set_settings(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::CapacitySettingsInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_set_capacity_settings(&body)?))
}

async fn set_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::CapacityTaskInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_set_task_capacity(&id, &body)?))
}

async fn window_capacity(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_project_window_capacity(&id)?))
}

async fn set_window_capacity_paused(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<WindowCapacityPauseInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_set_project_window_capacity_paused(
        &id,
        body.paused,
        body.reason,
    )?))
}

async fn platform_qualification(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_platform_qualification()?))
}
