//! Per-bot Crew selection over HTTP: the versioned (v2) selection record, resolved against the
//! provider's live model list, so Crew setup and the Chief read and write opaque model and effort
//! ids instead of the silent six-label mapping.
//!
//! Reads (`GET`, `Local`):
//! - `GET /api/crew/projects/{project_id}/bots/{bot_id}/selection`
//! - `GET /api/crew/settings/default-roster/bots/{bot_id}/selection` (global default roster)
//!
//! Writes (`PUT`/`DELETE`, `Person` + `local_only` + `STATE_CHANGING`):
//! - `PUT /api/crew/projects/{project_id}/bots/{bot_id}/selection`
//! - `DELETE /api/crew/projects/{project_id}/bots/{bot_id}/selection`
//! - `PUT /api/crew/settings/default-roster/bots/{bot_id}/selection`
//! - `DELETE /api/crew/settings/default-roster/bots/{bot_id}/selection`

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{get, put};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn reads() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
            get(get_bot_selection),
        )
        .route(
            "/api/crew/settings/default-roster/bots/{bot_id}/selection",
            get(get_global_bot_selection),
        )
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
            put(put_bot_selection).delete(delete_bot_selection),
        )
        .route(
            "/api/crew/settings/default-roster/bots/{bot_id}/selection",
            put(put_global_bot_selection).delete(delete_global_bot_selection),
        )
}

async fn get_bot_selection(
    State(state): State<AppState>,
    Path((project_id, bot_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_bot_selection_view(&project_id, &bot_id)
            .await?,
    ))
}

async fn put_bot_selection(
    State(state): State<AppState>,
    Path((project_id, bot_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<wire::SetBotSelection>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_save_bot_selection(&project_id, &bot_id, body.selection)
            .await?,
    ))
}

async fn delete_bot_selection(
    State(state): State<AppState>,
    Path((project_id, bot_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_clear_bot_selection(&project_id, &bot_id)
            .await?,
    ))
}
async fn get_global_bot_selection(
    State(state): State<AppState>,
    Path(bot_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.crew_global_bot_selection_view(&bot_id).await?,
    ))
}

async fn put_global_bot_selection(
    State(state): State<AppState>,
    Path(bot_id): Path<String>,
    ApiJson(body): ApiJson<wire::SetBotSelection>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_save_global_bot_selection(&bot_id, body.selection)
            .await?,
    ))
}

async fn delete_global_bot_selection(
    State(state): State<AppState>,
    Path(bot_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.crew_clear_global_bot_selection(&bot_id).await?,
    ))
}
