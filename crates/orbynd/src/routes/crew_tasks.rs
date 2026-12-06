//! Crew Flow (Preview) over HTTP: the crews that have work, a crew's tasks with the ten cells of each, one task zoomed,
//! one task's checks, artifacts and diff, one task's Run page, the task that made one pull request, one of its reviewer
//! lanes in full, and one task's recorded EvalHistory samples. Reads only: eight GETs, each listed in
//! `orbyn_core::crew::changes::READS`, so Autopilot's N1 marker does not treat them as changes. The samples read is KC5
//! slice 4 read back: ids and enums
//! only, never lesson or brief text. Nothing here approves,
//! merges or reverts. Transport only: `orbyn_core::crew` builds every view and keeps the answer key, check text, repros,
//! thread ids and paths out of them; the Run page is the one read that names a check's command, and it never names the
//! key's id or its expectations (`docs/crew-run-page.md`). The artifacts read runs read-only git for its diff. The routes
//! are merged into `crew::routes` before its Preview layer, so with the flag off they answer as a route that is not there.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts as wire;
use orbyn_core::CoreError;
use orbyn_core::crew::Page;
use serde_json::json;

use crate::http::{ApiResult, AppState, QueryMap};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/flow/crews", get(crews))
        .route("/api/crew/flow/run-link", get(run_link))
        .route("/api/crew/flow/tasks", get(tasks))
        .route("/api/crew/flow/tasks/{id}", get(task))
        .route("/api/crew/flow/tasks/{id}/artifacts", get(task_artifacts))
        .route(
            "/api/crew/flow/tasks/{id}/artifacts/diff",
            get(task_artifacts_diff),
        )
        .route("/api/crew/flow/tasks/{id}/gates", get(task_gates))
        .route("/api/crew/flow/tasks/{id}/lanes", get(lanes))
        .route("/api/crew/flow/tasks/{id}/lanes/{lane_id}", get(lane_by_id))
        .route("/api/crew/flow/tasks/{id}/run", get(run))
        .route("/api/crew/tasks/{id}/ledger", get(task_ledger))
        .route("/api/crew/tasks/{id}/samples", get(task_samples))
}

pub fn writes() -> Router<AppState> {
    Router::new().route(
        "/api/crew/flow/tasks/{id}/artifacts/prune",
        post(prune_task_artifacts),
    )
}

pub(super) fn number(query: &QueryMap, name: &str) -> Result<Option<u32>, CoreError> {
    query
        .0
        .get(name)
        .map(|text| {
            text.parse::<u32>()
                .map_err(|_| CoreError::Invalid(format!("{name} is a whole number")))
        })
        .transpose()
}

pub(super) fn page(query: &QueryMap) -> Result<Page, CoreError> {
    Page::new(number(query, "limit")?, number(query, "offset")?)
}

/// `limit` and `offset`.
async fn crews(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_crews(page(&query)?)?))
}

/// `crew` (required), `filter`, `engine`, `q`, `limit`, `offset`.
async fn tasks(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    let get = |name: &str| query.0.get(name).map(String::as_str);
    let crew = get("crew").ok_or_else(|| CoreError::Invalid("crew is required".into()))?;
    Ok(Json(state.core.crew_flow_tasks(
        crew,
        get("filter"),
        get("engine"),
        get("q"),
        page(&query)?,
    )?))
}

async fn task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_task(&id)?))
}

/// The task's checks, the artifacts they named and the change they read. Read-only, and the only Flow route that reads git.
async fn task_artifacts(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_task_artifacts(&id).await?))
}

/// The task's pinned read-only unified diff (`base..checked_commit`) and checkout head.
async fn task_artifacts_diff(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_task_artifacts_diff(&id).await?))
}

/// The task's read-only gate provenance rows with H1-gated reasons.
async fn task_gates(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_task_gates(&id).await?))
}

/// Prunes local artifact blobs for a closed task (and any closed linked fix tasks) while keeping their hashes.
async fn prune_task_artifacts(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let pruned = state.core.prune_crew_task_artifacts(
        &id,
        wire::FlowArtifactPrunedReason::Manual,
        "person",
    )?;
    Ok(Json(json!({ "pruned": pruned })))
}

/// `lane` (required): the lane's own name, as the task zoom shows it.
async fn lanes(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    let lane = query
        .0
        .get("lane")
        .map(String::as_str)
        .ok_or_else(|| CoreError::Invalid("lane is required".into()))?;
    Ok(Json(state.core.crew_flow_lane(&id, lane).await?))
}

/// One reviewer lane of a task by its lane name (`lane_id`), as the task zoom shows it.
async fn lane_by_id(
    State(state): State<AppState>,
    Path((id, lane_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_lane(&id, &lane_id).await?))
}

/// One task's Run page: its prompt, the checks the verifier ran, what was not verified and the pull request it made.
async fn run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_run(&id)?))
}

/// Verifies one task's signed run proof on this device. No body; read-only cryptographic check, mounted behind `local_only`.
pub(super) async fn verify_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_flow_run_verify(&id)?))
}

/// `project` (required) and `number` (required): the Crew task whose run published that project's pull request, for the
/// pull request page's Run tab. `404` when no task made it, and for a project the service does not know.
async fn run_link(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    let project = query
        .0
        .get("project")
        .map(String::as_str)
        .ok_or_else(|| CoreError::Invalid("project is required".into()))?;
    let number =
        number(&query, "number")?.ok_or_else(|| CoreError::Invalid("number is required".into()))?;
    Ok(Json(state.core.crew_run_link(project, u64::from(number))?))
}

/// One task's EvalHistory samples (KC5 slice 4 read): the sample its start recorded and the outcome it ended with.
/// Ids and enums only, never lesson or brief text; an unknown task is `404 not_found`.
async fn task_samples(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_task_samples(&id)?))
}

/// One task's ledger lines (KC8): the resume, the stop after a second death, the excused off time, a cancel, a re-run of
/// the checks and a restart of a stopped task, oldest first. `limit` and `offset`. A kind, a time and at most one number
/// or fixed word per line; an unknown task is `404 not_found`.
async fn task_ledger(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: QueryMap,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_task_ledger(&id, page(&query)?)?))
}
