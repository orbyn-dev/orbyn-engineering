//! Thin HTTP transport for Parallel Reality Testing (Phase 5).
//! Registered behind Crew Preview. `GET` is Local; all mutations are Person + `local_only`.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

#[cfg(test)]
mod complexity_tests;
#[cfg(test)]
mod tests;

pub fn reads() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/reality", get(list_runs))
        .route("/api/crew/projects/{id}/reality/{run_id}", get(inspect_run))
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/reality", post(start_run))
        .route(
            "/api/crew/projects/{id}/reality/{run_id}/bind",
            post(bind_comparison),
        )
        .route(
            "/api/crew/projects/{id}/reality/{run_id}/complexity",
            post(evaluate_complexity),
        )
        .route(
            "/api/crew/projects/{id}/reality/{run_id}/import",
            post(import_measurements),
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

async fn inspect_run(
    State(state): State<AppState>,
    Path((project, run_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewRealityRun>> {
    Ok(Json(state.core.reality_run(&project, &run_id)?))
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

async fn bind_comparison(
    State(state): State<AppState>,
    Path((project, run_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::BindRealityComparisonRequest>,
) -> ApiResult<Json<wire::RealityBindingSummary>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_bind_reality_summary(
                &project,
                &run_id,
                &input.comparison_id,
                input.candidate_map,
            )
            .await?,
    ))
}

async fn evaluate_complexity(
    State(state): State<AppState>,
    Path((project, run_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::RealityComplexityRequest>,
) -> ApiResult<Json<wire::RealityComplexityReport>> {
    Ok(Json(
        state
            .core
            .crew_reality_evaluate_complexity(&project, &run_id, input)
            .await?,
    ))
}

async fn import_measurements(
    State(state): State<AppState>,
    Path((project, run_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ImportRealityMeasurementsRequest>,
) -> ApiResult<Json<wire::CrewRealityRun>> {
    if let Some(profile) = input.gate_profile {
        state
            .core
            .crew_counterexample_verify_gates_for_run(
                &project,
                &run_id,
                &input.comparison_id,
                &profile,
            )
            .await?;
    }
    Ok(Json(
        state
            .core
            .import_counterexample_measurements(&project, &run_id, &input.comparison_id)
            .await?,
    ))
}

async fn cancel_run(
    State(state): State<AppState>,
    Path((project, run_id)): Path<(String, String)>,
) -> ApiResult<Json<wire::CrewRealityRun>> {
    Ok(Json(
        state.core.cancel_reality_run(&project, &run_id, "person")?,
    ))
}
