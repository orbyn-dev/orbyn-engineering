//! Thin HTTP transport for Engineering Time Machine disposable Git replay.
//! Registered behind Crew Preview and the local-device gate. Person middleware protects writes.

use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Json, Router};
use orbyn_contracts as wire;
use tokio::sync::watch;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/time-machine/replay", post(replay))
}

async fn replay(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::TimeMachineReplayRequest>,
) -> ApiResult<Json<wire::TimeMachineReplayResponse>> {
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    Ok(Json(
        state
            .core
            .crew_time_machine_replay(&project, input, cancel_rx)
            .await?,
    ))
}
