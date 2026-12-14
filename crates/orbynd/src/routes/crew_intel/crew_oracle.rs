//! Independent oracle over HTTP (Crew Preview, #2745).
//!
//! Three Local reads: settings/tool readiness (`GET /api/crew/oracle`), project report (`GET /api/crew/oracle/report`),
//! and single-task report (`GET /api/crew/oracle/tasks/{id}`).
//! Two Person writes behind `local_only` and `STATE_CHANGING`: `POST /api/crew/oracle/settings` and
//! `POST /api/crew/oracle/tasks/{id}/run`. Transport only: `orbyn_core::crew::oracle` owns every rule.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts as wire;
use orbyn_core::CoreError;

use crate::http::{ApiJson, ApiResult, AppState, QueryMap};

pub fn reads() -> Router<AppState> {
    Router::new()
        .route("/api/crew/oracle", get(state))
        .route("/api/crew/oracle/report", get(report))
        .route("/api/crew/oracle/tasks/{id}", get(task_report))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/oracle/settings", post(set_settings))
        .route("/api/crew/oracle/tasks/{id}/run", post(run_task))
}

fn project(query: &QueryMap) -> Result<String, CoreError> {
    query
        .0
        .get("project")
        .cloned()
        .ok_or_else(|| CoreError::Invalid("project is required".into()))
}

fn days(query: &QueryMap) -> Result<Option<u32>, CoreError> {
    query
        .0
        .get("days")
        .map(|text| {
            text.parse::<u32>()
                .map_err(|_| CoreError::Invalid("days must be 30, 60, or 90".into()))
        })
        .transpose()
}

async fn state(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_oracle_state(&project(&query)?).await?))
}

async fn report(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_oracle_report(&project(&query)?, days(&query)?)?,
    ))
}

async fn task_report(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_oracle_task_report(&id)?))
}

async fn set_settings(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::OracleSettingsInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_set_oracle_settings(&body).await?))
}

async fn run_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_run_oracle_for_task(&id).await?))
}
