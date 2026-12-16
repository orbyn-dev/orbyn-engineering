//! Thin HTTP transport for Always-On Crew Observations and Runner Leases (Phase 3).
//! Registered behind Crew Preview. `GET` is Local; dismissal is Person + `local_only`.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiResult, AppState};

#[cfg(test)]
mod tests;

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/always-on", get(state))
}

pub fn writes() -> Router<AppState> {
    Router::new().route(
        "/api/crew/projects/{id}/always-on/observations/{obs_id}/dismiss",
        post(dismiss_observation),
    )
}

async fn state(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::AlwaysOnState>> {
    Ok(Json(state.core.crew_always_on_state(&project)?))
}

async fn dismiss_observation(
    State(state): State<AppState>,
    Path((project, obs_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::AlwaysOnObservation>> {
    Ok(Json(
        state
            .core
            .crew_dismiss_always_on_observation(&project, &obs_id)?,
    ))
}
