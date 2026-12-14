//! ADE ↔ IDE mode status, mode switching, file open and selection handoff routes.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/ide/status", get(ide_status))
        .route("/api/ide/mode", post(set_ide_mode))
        .route("/api/ide/open", post(open_in_ide))
        .route("/api/ide/handoff", post(handoff_ide_selection))
}

async fn ide_status(State(state): State<AppState>) -> Json<orbyn_contracts::IdeStatus> {
    Json(state.core.ide_status())
}

async fn set_ide_mode(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<orbyn_contracts::SetIdeMode>,
) -> ApiResult<Json<orbyn_contracts::IdeStatus>> {
    Ok(Json(state.core.set_ide_mode(body)?))
}

async fn open_in_ide(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<orbyn_contracts::IdeOpenFileRequest>,
) -> ApiResult<Json<orbyn_contracts::IdeStatus>> {
    Ok(Json(state.core.open_in_ide(body)?))
}

async fn handoff_ide_selection(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<orbyn_contracts::IdeSelectionHandoff>,
) -> ApiResult<StatusCode> {
    state.core.handoff_ide_selection(body)?;
    Ok(StatusCode::NO_CONTENT)
}
