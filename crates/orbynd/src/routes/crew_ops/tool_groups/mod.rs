//! `GET /api/crew/threads/{id}/tool-groups`: trusted Code Mode tool-call groups for Explain.
//!
//! Local read behind the Crew Preview gate: it joins recorded Code Mode runs of one thread to the
//! recorded tool-call events that name them, never guesses a parent by proximity.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::get;

use crate::http::{ApiResult, AppState};

pub fn reads() -> Router<AppState> {
    Router::new().route(
        "/api/crew/threads/{id}/tool-groups",
        get(get_thread_tool_groups),
    )
}

async fn get_thread_tool_groups(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_thread_tool_groups(&id)?))
}
