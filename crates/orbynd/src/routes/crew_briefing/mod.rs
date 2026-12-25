//! Thin HTTP transport for Crew Return Briefing & Connected Conditional Routines (Phase 6).
//! Registered behind Crew Preview. `GET` is Local; routine writes are Person + `local_only`.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;
use orbyn_core::crew::briefing::OutcomeDigestReport;
use serde::Deserialize;

use crate::http::{ApiJson, ApiResult, AppState};

#[cfg(test)]
mod tests;

const DEFAULT_OUTCOME_DIGEST_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

#[derive(Deserialize)]
struct OutcomeDigestQuery {
    window_start_ms: Option<i64>,
    window_end_ms: Option<i64>,
}

pub fn reads() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/briefing", get(briefing))
        .route(
            "/api/crew/projects/{id}/outcome-digest",
            get(outcome_digest),
        )
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/routines", post(create_routine))
        .route(
            "/api/crew/projects/{id}/routines/{routine_id}/approve",
            post(approve_routine),
        )
        .route(
            "/api/crew/projects/{id}/routines/{routine_id}/link",
            post(link_routine),
        )
        .route(
            "/api/crew/projects/{id}/routines/{routine_id}",
            delete(delete_routine),
        )
}

async fn briefing(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::CrewReturnBriefing>> {
    Ok(Json(state.core.crew_return_briefing(&project)?))
}

async fn outcome_digest(
    State(state): State<AppState>,
    Path(project): Path<String>,
    Query(query): Query<OutcomeDigestQuery>,
) -> ApiResult<Json<OutcomeDigestReport>> {
    let now_ms = i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .unwrap_or(0);
    let window_end_ms = query.window_end_ms.unwrap_or(now_ms);
    let window_start_ms = query
        .window_start_ms
        .unwrap_or_else(|| window_end_ms.saturating_sub(DEFAULT_OUTCOME_DIGEST_WINDOW_MS));
    Ok(Json(state.core.crew_outcome_digest(
        &project,
        window_start_ms,
        window_end_ms,
    )?))
}

async fn create_routine(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(req): ApiJson<wire::CreateRoutineChainRequest>,
) -> ApiResult<(StatusCode, Json<wire::CrewRoutineChain>)> {
    let created = state
        .core
        .create_crew_routine_chain(&project, req, "person")?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn delete_routine(
    State(state): State<AppState>,
    Path((project, routine_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    state
        .core
        .delete_crew_routine_chain(&project, &routine_id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn approve_routine(
    State(state): State<AppState>,
    Path((project, routine_id)): Path<(String, String)>,
    ApiJson(req): ApiJson<wire::ApproveRoutineRequest>,
) -> ApiResult<Json<wire::CrewRoutineReceipt>> {
    Ok(Json(state.core.approve_crew_routine_chain(
        &project,
        &routine_id,
        &req.source_revision,
    )?))
}

async fn link_routine(
    State(state): State<AppState>,
    Path((project, routine_id)): Path<(String, String)>,
    ApiJson(req): ApiJson<wire::LinkRoutineChainRequest>,
) -> ApiResult<Json<wire::CrewRoutineChain>> {
    Ok(Json(state.core.link_crew_routine_chain(
        &project,
        &routine_id,
        req.next_routine_id.as_deref(),
        "person",
    )?))
}
