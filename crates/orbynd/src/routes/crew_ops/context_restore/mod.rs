//! K9-a person-selected recorded-context restore routes (Local, parent conversation, trusted
//! project): candidate list, select and cancel. Selection never starts or queues a run; the chosen
//! recorded items are injected once into the next non-bare worker run.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_core::CoreError;
use serde::Deserialize;

use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn reads() -> Router<AppState> {
    Router::new().route(
        "/api/crew/threads/{id}/session/restore/candidates",
        get(get_restore_candidates),
    )
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/threads/{id}/session/restore/select",
            post(select_restore_context),
        )
        .route(
            "/api/crew/threads/{id}/session/restore/cancel",
            post(cancel_restore_context),
        )
}

#[derive(Deserialize)]
struct CandidatesQuery {
    worker: Option<String>,
    episode: Option<String>,
}

async fn get_restore_candidates(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<CandidatesQuery>,
) -> ApiResult<impl IntoResponse> {
    let worker = query
        .worker
        .as_deref()
        .filter(|worker| !worker.trim().is_empty())
        .ok_or_else(|| CoreError::Invalid("worker is required".into()))?;
    Ok(Json(state.core.crew_context_restore_candidates(
        &id,
        worker,
        query.episode.as_deref(),
    )?))
}

async fn select_restore_context(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::SelectContextRestoreRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_context_restore_select(&id, &body)?))
}

async fn cancel_restore_context(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<wire::CancelContextRestoreRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_context_restore_cancel(&id, &body)?))
}
