//! Thin HTTP transport for Living Engineering Memory (project decisions).
//! Registered behind Crew Preview and the local-device gate. Person middleware protects writes.

use axum::extract::{Path, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use orbyn_contracts as wire;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/decisions", get(list).post(record))
        .route(
            "/api/crew/projects/{id}/decisions/{decision_id}/supersede",
            post(supersede),
        )
        .route(
            "/api/crew/projects/{id}/decisions/{decision_id}/evidence",
            post(attach_evidence),
        )
        .route(
            "/api/crew/projects/{id}/decisions/{decision_id}/intent-debug",
            post(intent_debug),
        )
        .route(
            "/api/crew/projects/{id}/decisions/{decision_id}",
            delete(remove),
        )
}

async fn list(
    State(state): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Json<wire::CrewDecisionProject>> {
    Ok(Json(state.core.crew_decisions_project(&project)?))
}

async fn record(
    State(state): State<AppState>,
    Path(project): Path<String>,
    ApiJson(input): ApiJson<wire::RecordDecisionRequest>,
) -> ApiResult<Json<wire::CrewDecision>> {
    Ok(Json(state.core.crew_record_decision(&project, input)?))
}

async fn supersede(
    State(state): State<AppState>,
    Path((project, decision_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::SupersedeDecisionRequest>,
) -> ApiResult<Json<wire::CrewDecision>> {
    Ok(Json(state.core.crew_supersede_decision(
        &project,
        &decision_id,
        input,
    )?))
}

async fn attach_evidence(
    State(state): State<AppState>,
    Path((project, decision_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::AttachDecisionEvidenceRequest>,
) -> ApiResult<Json<wire::CrewDecision>> {
    Ok(Json(state.core.crew_attach_decision_evidence(
        &project,
        &decision_id,
        input,
    )?))
}

async fn intent_debug(
    State(state): State<AppState>,
    Path((project, decision_id)): Path<(String, String)>,
    ApiJson(input): ApiJson<wire::IntentDebugRequest>,
) -> ApiResult<Json<wire::IntentDebugReport>> {
    Ok(Json(state.core.crew_decision_intent_debug(
        &project,
        &decision_id,
        input,
    )?))
}

async fn remove(
    State(state): State<AppState>,
    Path((project, decision_id)): Path<(String, String)>,
) -> ApiResult<Json<()>> {
    state.core.crew_delete_decision(&project, &decision_id)?;
    Ok(Json(()))
}
