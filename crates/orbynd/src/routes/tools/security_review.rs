//! Private security review routes (all `Person`-class, owner-only local storage).
//!
//! - `POST /api/projects/{id}/security-reviews/preview`
//! - `GET /api/projects/{id}/security-reviews`
//! - `POST /api/projects/{id}/security-reviews`
//! - `GET /api/projects/{id}/security-reviews/{report_id}`
//! - `DELETE /api/projects/{id}/security-reviews/{report_id}`
//! - `PATCH /api/projects/{id}/security-reviews/{report_id}/findings/{finding_id}`

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use orbyn_contracts::{
    SecurityReviewScopeRequest, StartSecurityReviewRequest, UpdateFindingDispositionRequest,
};
use orbyn_core::tools::security_review;

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/projects/{id}/security-reviews/preview",
            post(preview_scope),
        )
        .route(
            "/api/projects/{id}/security-reviews",
            get(list_reports).post(start_review),
        )
        .route(
            "/api/projects/{id}/security-reviews/{report_id}",
            get(get_report).delete(delete_report),
        )
        .route(
            "/api/projects/{id}/security-reviews/{report_id}/findings/{finding_id}",
            patch(update_finding_disposition),
        )
}

async fn preview_scope(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<SecurityReviewScopeRequest>,
) -> ApiResult<impl IntoResponse> {
    if !body.project_id.is_empty() && body.project_id != id {
        return Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "project_id does not match the requested project",
        ));
    }
    let preview = security_review::preview_scope(&state.core, &id, &body.selected_paths)?;
    Ok(Json(preview))
}

async fn list_reports(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let summaries = security_review::list_reports(&state.core, &id)?;
    Ok(Json(summaries))
}

async fn start_review(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(mut body): ApiJson<StartSecurityReviewRequest>,
) -> ApiResult<impl IntoResponse> {
    if !body.project_id.is_empty() && body.project_id != id {
        return Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "project_id does not match the requested project",
        ));
    }
    body.project_id = id;
    let report = security_review::run_private_review(&state.core, &body)?;
    Ok((StatusCode::CREATED, Json(report)))
}

async fn get_report(
    State(state): State<AppState>,
    Path((id, report_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    let report = security_review::get_report(&state.core, &id, &report_id)?;
    Ok(Json(report))
}

async fn delete_report(
    State(state): State<AppState>,
    Path((id, report_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    security_review::delete_report(&state.core, &id, &report_id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_finding_disposition(
    State(state): State<AppState>,
    Path((id, report_id, finding_id)): Path<(String, String, String)>,
    ApiJson(body): ApiJson<UpdateFindingDispositionRequest>,
) -> ApiResult<impl IntoResponse> {
    let finding = security_review::update_finding_disposition(
        &state.core,
        &id,
        &report_id,
        &finding_id,
        body.disposition,
    )?;
    Ok(Json(finding))
}
