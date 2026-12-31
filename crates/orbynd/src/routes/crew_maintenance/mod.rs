//! Thin HTTP transport for Autonomous Engineering Maintenance & Continuous Verification (Phase 7).
//! Registered behind Crew Preview. `GET` is Local; writes are Person + `local_only`.

use axum::extract::{FromRequest, Path, Request, State};
use axum::http::{StatusCode, header};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use orbyn_contracts as wire;
use serde::Deserialize;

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
        .route(
            "/api/crew/projects/{id}/maintenance/policy",
            put(set_policy),
        )
        .route(
            "/api/crew/projects/{id}/maintenance/pause",
            post(pause_policy),
        )
        .route(
            "/api/crew/projects/{id}/maintenance/revoke",
            post(revoke_policy),
        )
        .route(
            "/api/crew/projects/{id}/maintenance/trigger",
            post(trigger_maintenance),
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PauseMaintenanceBody {
    #[serde(default = "default_paused")]
    paused: bool,
    job_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RevokeMaintenanceBody {
    job_key: Option<String>,
}

fn default_paused() -> bool {
    true
}

async fn set_policy(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(req): ApiJson<wire::SetMaintenancePolicyRequest>,
) -> ApiResult<Json<wire::AutonomousMaintenancePolicy>> {
    Ok(Json(state.core.set_autonomous_maintenance_policy(
        &project, req, "person",
    )?))
}

async fn pause_policy(
    State(state): State<AppState>,
    Path(project): Path<String>,
    request: Request,
) -> ApiResult<Json<wire::AutonomousMaintenancePolicy>> {
    let paused = if request.headers().contains_key(header::CONTENT_TYPE) {
        let ApiJson(body) = ApiJson::<PauseMaintenanceBody>::from_request(request, &state).await?;
        if let Some(key) = body.job_key {
            if body.paused {
                return Err(orbyn_core::CoreError::Invalid(
                    "confirming an effect requires resume".into(),
                )
                .into());
            }
            return Ok(Json(
                state
                    .core
                    .resolve_autonomous_effect(&project, &key, false)?,
            ));
        }
        body.paused
    } else {
        true
    };
    Ok(Json(state.core.pause_autonomous_maintenance(
        &project, paused, "person",
    )?))
}

async fn revoke_policy(
    State(state): State<AppState>,
    Path(project): Path<String>,
    request: Request,
) -> ApiResult<Json<wire::AutonomousMaintenancePolicy>> {
    if request.headers().contains_key(header::CONTENT_TYPE) {
        let ApiJson(body) = ApiJson::<RevokeMaintenanceBody>::from_request(request, &state).await?;
        if let Some(key) = body.job_key {
            return Ok(Json(
                state.core.resolve_autonomous_effect(&project, &key, true)?,
            ));
        }
    }
    Ok(Json(
        state
            .core
            .revoke_autonomous_maintenance(&project, "person")?,
    ))
}

async fn trigger_maintenance(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(req): ApiJson<wire::AutonomousTriggerRequest>,
) -> ApiResult<Json<wire::AutonomousTriggerOutcome>> {
    Ok(Json(
        state
            .core
            .trigger_autonomous_maintenance(&project, req, None)?,
    ))
}
