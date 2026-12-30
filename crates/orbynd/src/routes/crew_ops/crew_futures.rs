//! Registered behind Crew Preview and the local-device gate. The service-wide
//! Person middleware protects every mutation, including preview creation.
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/futures", get(list).put(configure))
        .route("/api/crew/projects/{id}/futures/preview", post(preview))
        .route("/api/crew/projects/{id}/futures/rehearsal", post(rehearsal))
        .route(
            "/api/crew/projects/{id}/futures/{experiment}",
            get(inspect).delete(delete),
        )
        .route(
            "/api/crew/projects/{id}/futures/{experiment}/start",
            post(start),
        )
        .route(
            "/api/crew/projects/{id}/futures/{experiment}/decide",
            post(decide),
        )
        .route(
            "/api/crew/projects/{id}/futures/{experiment}/cancel",
            post(cancel),
        )
}

async fn list(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::FuturesProject>> {
    Ok(Json(state.core.crew_futures_project(&project)?))
}

async fn configure(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(settings): ApiJson<wire::FuturesSettings>,
) -> ApiResult<Json<wire::FuturesProject>> {
    Ok(Json(
        state
            .core
            .crew_futures_configure(&project, settings.enabled)?,
    ))
}

async fn preview(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::FuturesPreview>,
) -> ApiResult<Json<wire::FuturesExperiment>> {
    Ok(Json(
        state.core.crew_futures_preview(&project, input).await?,
    ))
}

async fn rehearsal(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::FutureStateRehearsalRequest>,
) -> ApiResult<Json<wire::FutureStateRehearsalResponse>> {
    let (_tx, cancel) = tokio::sync::watch::channel(false);
    Ok(Json(
        state
            .core
            .crew_futures_run_rehearsal(&project, input, cancel)
            .await?,
    ))
}

async fn inspect(
    State(state): State<AppState>,
    Path((project, id)): Path<(String, String)>,
) -> ApiResult<Json<wire::FuturesExperiment>> {
    Ok(Json(state.core.crew_futures_inspect(&project, &id)?))
}

async fn start(
    State(state): State<AppState>,
    Path((project, id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::FuturesStart>,
) -> ApiResult<Json<wire::FuturesExperiment>> {
    Ok(Json(
        state.core.crew_futures_start(&project, &id, input).await?,
    ))
}

async fn decide(
    State(state): State<AppState>,
    Path((project, id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::FuturesDecision>,
) -> ApiResult<Json<wire::FuturesExperiment>> {
    Ok(Json(
        state.core.crew_futures_decide(&project, &id, input).await?,
    ))
}

async fn cancel(
    State(state): State<AppState>,
    Path((project, id)): Path<(String, String)>,
) -> ApiResult<Json<wire::FuturesExperiment>> {
    Ok(Json(state.core.crew_futures_cancel(&project, &id)?))
}

async fn delete(
    State(state): State<AppState>,
    Path((project, id)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state.core.crew_futures_delete(&project, &id)?;
    Ok(Json(()))
}
