//! Thin HTTP transport for Crew Continuity & Explicit Authorized Fallback Policy.
//! Registered behind Crew Preview. `GET` is Local; all mutations are Person + `local_only`.

use axum::extract::{Path, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/continuity", get(state))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/projects/{id}/continuity/policy",
            post(set_policy),
        )
        .route(
            "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/resume",
            post(resume_checkpoint),
        )
        .route(
            "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/abandon",
            post(abandon_checkpoint),
        )
        .route(
            "/api/crew/projects/{id}/continuity/holds/{hold_id}",
            delete(clear_hold),
        )
}

async fn state(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::CrewContinuityState>> {
    Ok(Json(state.core.crew_continuity_state(&project)?))
}

async fn set_policy(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::SetFallbackPolicyRequest>,
) -> ApiResult<Json<wire::CrewFallbackPolicy>> {
    Ok(Json(state.core.crew_set_fallback_policy(&project, input)?))
}

async fn resume_checkpoint(
    State(state): State<AppState>,
    Path((project, checkpoint_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewWorkerCheckpoint>> {
    Ok(Json(
        state
            .core
            .crew_resume_worker_checkpoint(&project, &checkpoint_id)?,
    ))
}

async fn abandon_checkpoint(
    State(state): State<AppState>,
    Path((project, checkpoint_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewWorkerCheckpoint>> {
    Ok(Json(state.core.crew_abandon_worker_checkpoint(
        &project,
        &checkpoint_id,
    )?))
}

async fn clear_hold(
    State(state): State<AppState>,
    Path((project, hold_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewProviderHold>> {
    Ok(Json(
        state.core.crew_clear_provider_hold(&project, &hold_id)?,
    ))
}

#[cfg(test)]
mod tests;
