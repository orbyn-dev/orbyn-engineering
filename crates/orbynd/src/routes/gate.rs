//! Standalone review gate history (`GET /api/gate/history`, `t-gate-log`).

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::get;

use crate::http::{ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/gate/history", get(history))
        .route("/api/threads/{id}/runs/{run}/gate", get(thread_gate))
}

async fn history(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.gate_history()?))
}

async fn thread_gate(
    State(state): State<AppState>,
    Path((id, run)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.thread_gate_evidence(&id, &run).await?))
}
