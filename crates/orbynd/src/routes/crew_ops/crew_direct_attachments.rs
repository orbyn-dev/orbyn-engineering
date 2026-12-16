//! `GET /api/crew/threads/{id}/bots/{bot_id}/attachments`: the chosen bot's real attachment
//! capabilities and per-message bounds for the direct composer. Local read, Crew Preview gated.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::get;

use crate::http::{ApiResult, AppState};

pub fn reads() -> Router<AppState> {
    Router::new().route(
        "/api/crew/threads/{id}/bots/{bot_id}/attachments",
        get(get_direct_attachment_capabilities),
    )
}

async fn get_direct_attachment_capabilities(
    State(state): State<AppState>,
    Path((id, bot_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .crew_direct_attachment_capabilities(&id, &bot_id)
            .await?,
    ))
}
