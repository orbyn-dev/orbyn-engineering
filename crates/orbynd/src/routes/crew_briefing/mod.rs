//! Thin HTTP transport for Crew Return Briefing & Connected Conditional Routines (Phase 6).
//! Registered behind Crew Preview. `GET` is Local; routine writes are Person + `local_only`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

#[cfg(test)]
mod tests;

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/briefing", get(briefing))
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
