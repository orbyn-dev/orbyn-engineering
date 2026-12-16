//! Reusable Crew workflows: project-scoped plan templates. The read is Local; deleting is a Person
//! write. Saving and starting from a template happen through `crew_delegate` in the Chief turn, never
//! through a silent HTTP write.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{delete, get};

use crate::http::{ApiResult, AppState};

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/workflows", get(list_workflows))
}

pub fn writes() -> Router<AppState> {
    Router::new().route(
        "/api/crew/projects/{id}/workflows/{workflow_id}",
        delete(delete_workflow),
    )
}

async fn list_workflows(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.crew_project_workflows(&project_id)?))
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
