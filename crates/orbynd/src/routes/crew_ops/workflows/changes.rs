//! Conversational workflow change proposals over HTTP (#4575).
//!
//! Snapshot is a Local read; preview, apply, reject, and undo are Person-class, local-only writes
//! (`actor_is_person = true` after `orbynd`'s person-key + `local_only` middleware). Preview stores
//! a pending proposal without mutating live settings; only explicit person confirmation applies it.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_core::CoreError;
use orbyn_core::crew::{
    ProposalSourceOrigin, WorkflowChangePatch, WorkflowChangeProposalRequest,
    parse_conversational_workflow_request,
};
use serde::Deserialize;

use crate::http::{ApiResult, AppState};

const DEFAULT_PROPOSAL_TTL_MS: i64 = 3_600_000;

fn default_source_origin() -> ProposalSourceOrigin {
    ProposalSourceOrigin::HumanChat
}

fn default_timezone() -> String {
    "UTC".to_owned()
}

fn now_ms() -> i64 {
    i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewWorkflowChangeBody {
    #[serde(default = "default_source_origin")]
    source_origin: ProposalSourceOrigin,
    #[serde(default)]
    raw_request_text: Option<String>,
    #[serde(default)]
    patch: Option<WorkflowChangePatch>,
    #[serde(default = "default_timezone")]
    timezone: String,
    #[serde(default)]
    expires_at_utc_ms: Option<i64>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    affected_runs: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyWorkflowChangeBody {
    expected_base_revision: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UndoWorkflowChangeBody {
    expected_revision: u64,
    undo_token: String,
}

pub(super) fn reads() -> Router<AppState> {
    Router::new().route(
        "/api/crew/projects/{id}/workflow-changes/snapshot",
        get(get_snapshot),
    )
}

pub(super) fn writes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/crew/projects/{id}/workflow-changes/preview",
            post(preview_change),
        )
        .route(
            "/api/crew/projects/{id}/workflow-changes/{proposal_id}/apply",
            post(apply_change),
        )
        .route(
            "/api/crew/projects/{id}/workflow-changes/{proposal_id}/reject",
            post(reject_change),
        )
        .route(
            "/api/crew/projects/{id}/workflow-changes/{proposal_id}/undo",
            post(undo_change),
        )
}

async fn get_snapshot(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state.core.project(&project_id)?;
    let snapshot = state
        .core
        .crew_workflow_change_config_snapshot(&project_id, now_ms());
    Ok(Json(snapshot))
}

async fn preview_change(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<PreviewWorkflowChangeBody>,
) -> ApiResult<impl IntoResponse> {
    state.core.project(&project_id)?;
    let now = now_ms();
    let expires_at_utc_ms = body
        .expires_at_utc_ms
        .unwrap_or_else(|| now.saturating_add(DEFAULT_PROPOSAL_TTL_MS));
    let request = if let Some(patch) = body.patch {
        WorkflowChangeProposalRequest {
            source_origin: body.source_origin,
            raw_request_text: body.raw_request_text.clone(),
            patch,
            timezone: body.timezone,
            expires_at_utc_ms,
            reason: body.reason.or(body.raw_request_text).unwrap_or_default(),
            affected_runs: body.affected_runs,
        }
    } else if let Some(raw) = body.raw_request_text {
        let mut parsed = parse_conversational_workflow_request(
            &raw,
            body.source_origin,
            body.timezone,
            expires_at_utc_ms,
            body.affected_runs,
        )
        .map_err(CoreError::from)?;
        if let Some(reason) = body.reason {
            parsed.reason = reason;
        }
        parsed
    } else {
        return Err(CoreError::Invalid("Provide either raw_request_text or patch.".into()).into());
    };
    let proposal = state
        .core
        .create_workflow_change_proposal(&project_id, request, now)
        .map_err(CoreError::from)?;
    Ok(Json(proposal))
}

async fn apply_change(
    State(state): State<AppState>,
    Path((project_id, proposal_id)): Path<(String, String)>,
    Json(body): Json<ApplyWorkflowChangeBody>,
) -> ApiResult<impl IntoResponse> {
    state.core.project(&project_id)?;
    let receipt = state
        .core
        .apply_workflow_change_proposal(
            &project_id,
            &proposal_id,
            body.expected_base_revision,
            true,
            now_ms(),
        )
        .map_err(CoreError::from)?;
    Ok(Json(receipt))
}

async fn reject_change(
    State(state): State<AppState>,
    Path((project_id, proposal_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    state.core.project(&project_id)?;
    let proposal = state
        .core
        .reject_workflow_change_proposal(&project_id, &proposal_id, true, now_ms())
        .map_err(CoreError::from)?;
    Ok(Json(proposal))
}

async fn undo_change(
    State(state): State<AppState>,
    Path((project_id, proposal_id)): Path<(String, String)>,
    Json(body): Json<UndoWorkflowChangeBody>,
) -> ApiResult<impl IntoResponse> {
    state.core.project(&project_id)?;
    let receipt = state
        .core
        .undo_workflow_change_proposal(
            &project_id,
            &proposal_id,
            body.expected_revision,
            &body.undo_token,
            true,
            now_ms(),
        )
        .map_err(CoreError::from)?;
    Ok(Json(receipt))
}
