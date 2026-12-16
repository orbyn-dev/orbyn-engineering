//! Thin HTTP transport for Counterexamples scenarios, runs and findings.
//! Registered behind Crew Preview and the local-device gate. The service-wide Person middleware
//! protects every mutation; reads are local. No product behaviour lives here.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/counterexamples", get(project_view))
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios",
            post(create),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}",
            get(inspect),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/revise",
            post(revise),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/accept",
            post(accept),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/retire",
            post(retire),
        )
}

async fn project_view(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::CounterexampleProject>> {
    Ok(Json(
        state.core.crew_counterexample_project(&project).await?,
    ))
}

async fn create(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(draft): ApiJson<wire::ScenarioDraft>,
) -> ApiResult<Json<wire::CounterexampleScenario>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_create(&project, draft, true)?,
    ))
}

async fn inspect(
    State(state): State<AppState>,
    Path((project, scenario)): Path<(String, String)>,
) -> ApiResult<Json<wire::CounterexampleScenario>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_scenario(&project, &scenario, None)?,
    ))
}

async fn revise(
    State(state): State<AppState>,
    Path((project, scenario)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ScenarioRevise>,
) -> ApiResult<Json<wire::CounterexampleScenario>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_revise(&project, &scenario, input)?,
    ))
}

async fn accept(
    State(state): State<AppState>,
    Path((project, scenario)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ScenarioDecision>,
) -> ApiResult<Json<wire::CounterexampleScenario>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_accept(&project, &scenario, input)?,
    ))
}

async fn retire(
    State(state): State<AppState>,
    Path((project, scenario)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ScenarioDecision>,
) -> ApiResult<Json<wire::CounterexampleScenario>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_retire(&project, &scenario, input)?,
    ))
}
