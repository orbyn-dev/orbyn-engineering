//! Thin HTTP transport for Parallel Reality Testing (Phase 5).
//! Registered behind Crew Preview. `GET` is Local; all mutations are Person + `local_only`.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

#[cfg(test)]
mod tests;

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/reality", get(list_runs))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/reality", post(start_run))
        .route(
            "/api/crew/projects/{id}/reality/{run_id}/evaluate",
            post(evaluate_candidate),
        )
        .route(
            "/api/crew/projects/{id}/reality/{run_id}/cancel",
            post(cancel_run),
        )
}

async fn list_runs(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::CrewRealityProject>> {
    Ok(Json(state.core.crew_reality_project(&project)?))
}

async fn start_run(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::StartRealityRunRequest>,
) -> ApiResult<Json<wire::CrewRealityRun>> {
    Ok(Json(
        state.core.create_reality_run(&project, input, "person")?,
    ))
}

async fn evaluate_candidate(
    State(state): State<AppState>,
    Path((project, _)): Path<(String, String)>,
    ApiJson(_): ApiJson<wire::RecordCandidateEvaluationRequest>,
) -> ApiResult<Json<wire::CrewRealityRun>> {
    // A person key authorizes a request, not the truth of its measurements.
    state.core.crew_reality_project(&project)?;
    Err(orbyn_core::CoreError::Invalid(
        "Caller-supplied scores cannot verify candidates. Use a measured comparison.".into(),
    )
    .into())
}

async fn cancel_run(
    State(state): State<AppState>,
    Path((project, run_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewRealityRun>> {
    Ok(Json(
        state.core.cancel_reality_run(&project, &run_id, "person")?,
    ))
}
