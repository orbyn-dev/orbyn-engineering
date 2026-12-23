//! Reusable Crew workflows: project-scoped plan templates. The read is Local; deleting is a Person
//! write. Saving and starting from a template happen through `crew_delegate` in the Chief turn, never
//! through a silent HTTP write.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use orbyn_contracts::CrewWorkflowBinding;

mod changes;

use crate::http::{ApiResult, AppState};

pub fn reads() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/workflows", get(list_workflows))
        .route(
            "/api/crew/projects/{id}/workflows/dry-run",
            post(dry_run_workflow),
        )
        .merge(changes::reads())
}

pub fn writes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/projects/{id}/workflows/{workflow_id}",
            delete(delete_workflow),
        )
        .merge(changes::writes())
}

async fn list_workflows(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_project_workflows(&project_id)?))
}

async fn dry_run_workflow(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(binding): Json<CrewWorkflowBinding>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.crew_workflow_dry_run(&project_id, &binding)?,
    ))
}

async fn delete_workflow(
    State(state): State<AppState>,
    Path((project_id, workflow_id)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state
        .core
        .crew_delete_project_workflow(&project_id, &workflow_id)?;
    Ok(Json(()))
}
