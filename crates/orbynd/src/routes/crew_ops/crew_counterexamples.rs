//! Thin HTTP transport for Counterexamples scenarios, runs, findings and four-version comparisons.
//! Registered behind Crew Preview and the local-device gate. The service-wide Person middleware
//! protects every mutation; reads are local. No product behaviour lives here.

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/counterexamples", get(project_view))
        .route(
            "/api/crew/projects/{id}/counterexamples/retention",
            post(retention),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios",
            post(create),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}",
            get(inspect).delete(delete_scenario),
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
        .route(
            "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/run",
            post(start),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/runs/{run}",
            get(run_inspect).delete(delete_run),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/runs/{run}/cancel",
            post(run_cancel),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/findings/{finding}",
            get(finding_inspect).delete(delete_finding),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/findings/{finding}/assign",
            post(assign),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/findings/{finding}/verify",
            post(verify),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/findings/{finding}/dismiss",
            post(dismiss),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/comparisons",
            post(compare_start),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}",
            get(comparison_inspect).delete(delete_comparison),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/cancel",
            post(compare_cancel),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/decide",
            post(decide),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/immunity",
            get(immunity_list),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/immunity/rules/{rule_id}/decide",
            post(immunity_decide_rule),
        )
        .route(
            "/api/crew/projects/{id}/counterexamples/immunity/evaluate",
            post(immunity_evaluate),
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

async fn retention(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(request): ApiJson<wire::CounterexampleRetentionRequest>,
) -> ApiResult<Json<wire::CounterexampleRetentionReport>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_retention(&project, request)?,
    ))
}

async fn create(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(draft): ApiJson<wire::ScenarioDraft>,
) -> ApiResult<Json<wire::CounterexampleScenario>> {
    // A person's manual scenario is active immediately; a proposal that names a correction,
    // message or decision stays a draft until a person accepts it.
    let active =
        draft.thread_id.is_none() && draft.message_id.is_none() && draft.decision_id.is_none();
    Ok(Json(
        state
            .core
            .crew_counterexample_create_with_autostart(&project, draft, active)
            .await?
            .scenario,
    ))
}

/// Optional version read: the inline card hydrates the scenario version it recorded.
#[derive(serde::Deserialize)]
pub(crate) struct ScenarioLookup {
    version: Option<u32>,
}

async fn inspect(
    State(state): State<AppState>,
    Path((project, scenario)): Path<(String, String)>,
    Query(lookup): Query<ScenarioLookup>,
) -> ApiResult<Json<wire::CounterexampleScenario>> {
    Ok(Json(state.core.crew_counterexample_scenario(
        &project,
        &scenario,
        lookup.version,
    )?))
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

async fn start(
    State(state): State<AppState>,
    Path((project, scenario)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ScenarioRunStart>,
) -> ApiResult<Json<wire::CounterexampleRun>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_start(&project, &scenario, input)
            .await?,
    ))
}

async fn run_inspect(
    State(state): State<AppState>,
    Path((project, run)): Path<(String, String)>,
) -> ApiResult<Json<wire::CounterexampleRun>> {
    Ok(Json(state.core.crew_counterexample_run(&project, &run)?))
}

async fn run_cancel(
    State(state): State<AppState>,
    Path((project, run)): Path<(String, String)>,
) -> ApiResult<Json<wire::CounterexampleRun>> {
    Ok(Json(state.core.crew_counterexample_cancel(&project, &run)?))
}

async fn finding_inspect(
    State(state): State<AppState>,
    Path((project, finding)): Path<(String, String)>,
) -> ApiResult<Json<wire::CounterexampleFinding>> {
    Ok(Json(
        state.core.crew_counterexample_finding(&project, &finding)?,
    ))
}

async fn assign(
    State(state): State<AppState>,
    Path((project, finding)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::AssignRepairRequest>,
) -> ApiResult<Json<wire::CounterexampleFinding>> {
    Ok(Json(state.core.crew_counterexample_assign_repair(
        &project, &finding, input,
    )?))
}

async fn verify(
    State(state): State<AppState>,
    Path((project, finding)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::FindingVerdict>,
) -> ApiResult<Json<wire::CounterexampleFinding>> {
    Ok(Json(state.core.crew_counterexample_verify_finding(
        &project, &finding, input,
    )?))
}

async fn dismiss(
    State(state): State<AppState>,
    Path((project, finding)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::FindingDecision>,
) -> ApiResult<Json<wire::CounterexampleFinding>> {
    Ok(Json(state.core.crew_counterexample_dismiss_finding(
        &project, &finding, input,
    )?))
}

async fn compare_start(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::ComparisonStart>,
) -> ApiResult<Json<wire::CounterexampleComparisonView>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_compare_start(&project, input)
            .await?,
    ))
}

async fn comparison_inspect(
    State(state): State<AppState>,
    Path((project, comparison)): Path<(String, String)>,
) -> ApiResult<Json<wire::CounterexampleComparisonView>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_comparison(&project, &comparison)
            .await?,
    ))
}

async fn decide(
    State(state): State<AppState>,
    Path((project, comparison)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ComparisonDecideRequest>,
) -> ApiResult<Json<wire::CounterexampleComparisonView>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_decide(&project, &comparison, input)
            .await?,
    ))
}

async fn delete_scenario(
    State(state): State<AppState>,
    Path((project, scenario)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state
        .core
        .crew_counterexample_delete_scenario(&project, &scenario)?;
    Ok(Json(()))
}

async fn delete_run(
    State(state): State<AppState>,
    Path((project, run)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state.core.crew_counterexample_delete_run(&project, &run)?;
    Ok(Json(()))
}

async fn delete_finding(
    State(state): State<AppState>,
    Path((project, finding)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state
        .core
        .crew_counterexample_delete_finding(&project, &finding)?;
    Ok(Json(()))
}

async fn delete_comparison(
    State(state): State<AppState>,
    Path((project, comparison)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state
        .core
        .crew_counterexample_delete_comparison(&project, &comparison)?;
    Ok(Json(()))
}

async fn compare_cancel(
    State(state): State<AppState>,
    Path((project, comparison)): Path<(String, String)>,
) -> ApiResult<Json<wire::CounterexampleComparisonView>> {
    Ok(Json(
        state
            .core
            .crew_counterexample_cancel_comparison(&project, &comparison)
            .await?,
    ))
}

async fn immunity_list(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::ImmunityProjectView>> {
    Ok(Json(state.core.crew_immunity_list(&project)?))
}

async fn immunity_decide_rule(
    State(state): State<AppState>,
    Path((project, rule_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::ImmunityRuleDecisionRequest>,
) -> ApiResult<Json<wire::ImmunityRuleRecord>> {
    Ok(Json(
        state
            .core
            .crew_immunity_decide_rule(&project, &rule_id, input)?,
    ))
}

async fn immunity_evaluate(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::ImmunityEvaluationRequest>,
) -> ApiResult<Json<wire::ImmunityEvaluationReport>> {
    Ok(Json(
        state.core.crew_immunity_evaluate(&project, input).await?,
    ))
}
