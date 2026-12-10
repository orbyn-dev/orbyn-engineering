//! The Crew Map, message and fact reads and lane-message write (Preview) over HTTP:
//! `GET /api/crew/flow/map`, `/messages` and `/facts` (listed in `orbyn_core::crew::changes::READS`),
//! and `POST /api/crew/flow/messages/send` (`writes()`, behind `local_only`, `Person`-class, and
//! listed in `STATE_CHANGING`). Merged into `crew::routes` before the Preview layer, so with the
//! flag off every route answers as a route that is not there.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts as wire;
use orbyn_core::CoreError;

use super::crew_tasks::page;
use crate::http::{ApiJson, ApiResult, AppState, QueryMap};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/flow/map", get(map))
        .route("/api/crew/flow/messages", get(messages))
        .route("/api/crew/flow/facts", get(facts))
}

/// The person's write to send a message directly into a worker lane. Merged into the `local_only` block of `crew::routes`.
pub fn writes() -> Router<AppState> {
    Router::new().route("/api/crew/flow/messages/send", post(send))
}

fn crew(query: &QueryMap) -> Result<&str, CoreError> {
    query
        .0
        .get("crew")
        .map(String::as_str)
        .ok_or_else(|| CoreError::Invalid("crew is required".into()))
}

/// `crew` (required).
async fn map(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_map(crew(&query)?).await?))
}

/// `crew` (required), `member`, `limit`, `offset`.
async fn messages(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_messages(
        crew(&query)?,
        query.0.get("member").map(String::as_str),
        page(&query)?,
    )?))
}

/// `crew` (required).
async fn facts(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_facts(crew(&query)?)?))
}

async fn send(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<wire::FlowSendMessageBody>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.crew_send_lane_message(&body, "user").await?,
    ))
}
