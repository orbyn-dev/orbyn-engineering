//! Thin HTTP transport for Autonomous Engineering Maintenance & Continuous Verification (Phase 7).
//! Registered behind Crew Preview. `GET` is Local; writes are Person + `local_only`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

#[cfg(test)]
mod tests;

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/maintenance", get(state))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/projects/{id}/maintenance/features",
            post(register_feature),
        )
        .route(
            "/api/crew/projects/{id}/maintenance/features/{feature_id}/watcher",
            post(set_watcher),
        )
        .route(
            "/api/crew/projects/{id}/maintenance/watcher",
            post(set_all_watchers),
        )
        .route(
            "/api/crew/projects/{id}/maintenance/features/{feature_id}/repair",
            post(request_repair),
        )
        .route(
            "/api/crew/projects/{id}/maintenance/design-frames",
            post(record_design_frames),
        )
}

async fn state(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::CrewMaintenanceState>> {
    Ok(Json(state.core.crew_maintenance_state(&project)?))
}

async fn register_feature(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(req): ApiJson<wire::RegisterFeatureHealthRequest>,
) -> ApiResult<(StatusCode, Json<wire::CrewFeatureHealth>)> {
    let feature = state.core.register_feature_watcher(&project, req)?;
    Ok((StatusCode::CREATED, Json(feature)))
}

async fn set_watcher(
    State(state): State<AppState>,
    Path((project, feature_id)): Path<(String, String)>,
    ApiJson(req): ApiJson<wire::SetFeatureWatcherRequest>,
) -> ApiResult<Json<wire::CrewFeatureHealth>> {
    Ok(Json(state.core.set_feature_watcher_enabled(
        &project,
        &feature_id,
        req.enabled,
    )?))
}

async fn set_all_watchers(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(req): ApiJson<wire::SetFeatureWatcherRequest>,
) -> ApiResult<Json<wire::CrewMaintenanceState>> {
    Ok(Json(
        state
            .core
            .set_all_feature_watchers_enabled(&project, req.enabled)?,
    ))
}

async fn request_repair(
    State(state): State<AppState>,
    Path((project, feature_id)): Path<(String, String)>,
    ApiJson(req): ApiJson<wire::RepairFeatureRequest>,
) -> ApiResult<Json<wire::RepairProposalDecision>> {
    Ok(Json(state.core.request_bounded_repair_for_feature(
        &project,
        &feature_id,
        req.revision.as_deref(),
    )?))
}

async fn record_design_frames(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(req): ApiJson<wire::RecordDesignFrameChangeRequest>,
) -> ApiResult<Json<wire::DesignFrameChangeResult>> {
    let affected_features =
        state
            .core
            .record_design_frame_change(&project, &req.frames, &req.revision)?;
    Ok(Json(wire::DesignFrameChangeResult { affected_features }))
}
