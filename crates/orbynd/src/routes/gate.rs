//! Standalone review gate history (`GET /api/gate/history`, `t-gate-log`).

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::get;

use crate::http::{ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/gate/history", get(history))
}

async fn history(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.gate_history()?))
}
