//! Reviewable project rule proposals over HTTP (Crew Preview, #4578).
//!
//! One read ([`reads`]): `GET /api/crew/projects/{id}/rule-proposals` (Local, Preview-gated).
//! Four human-only writes ([`writes`]): propose from verified correction, approve, reject, and
//! disable (retire) an active project rule. Every write is `Person` + `ENFORCED` + `local_only`,
//! behind `preview_gate`, and listed in `orbyn_core::crew::changes::STATE_CHANGING`.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_core::CoreError;
use orbyn_core::crew::lessons::{ProjectRuleProposal, ProposeProjectRuleRequest};
use serde::{Deserialize, Serialize};

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

/// Human reviewer marker recorded for person-key-enforced HTTP transitions (`actor_is_person = true`).
const PERSON_REVIEWER: &str = "person";
/// Default expiry window (90 days in ms) when `expires_at_ms` is omitted on propose.
const DEFAULT_EXPIRY_WINDOW_MS: i64 = 90 * 24 * 60 * 60 * 1000;

pub fn reads() -> Router<AppState> {
    Router::new().route("/api/crew/projects/{id}/rule-proposals", get(list))
}

/// Human-only writes. Merged into the `local_only` block of `crew::routes`.
pub fn writes() -> Router<AppState> {
    Router::new()
        .route("/api/crew/projects/{id}/rule-proposals", post(propose))
        .route(
            "/api/crew/projects/{id}/rule-proposals/{proposal_id}/approve",
            post(approve),
        )
        .route(
            "/api/crew/projects/{id}/rule-proposals/{proposal_id}/reject",
            post(reject),
        )
        .route(
            "/api/crew/projects/{id}/rule-proposals/{proposal_id}/disable",
            post(disable),
        )
}

#[derive(Serialize)]
struct RuleProposalListView {
    project_id: String,
    proposals: Vec<ProjectRuleProposal>,
}

#[derive(Deserialize)]
struct ProposeRuleBody {
    source_failure_id: String,
    source_evidence_ref: String,
    human_correction_id: String,
    correction_text: String,
    scope_pattern: String,
    expires_at_ms: Option<i64>,
}

#[derive(Deserialize)]
struct RevBody {
    rev: u32,
}

#[derive(Deserialize)]
struct ReasonRevBody {
    rev: u32,
    reason: Option<String>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn map_core<T>(result: orbyn_core::Result<T>) -> ApiResult<T> {
    result.map_err(|error| match error {
        CoreError::Invalid(message) => {
            ApiFailure::new(StatusCode::BAD_REQUEST, "invalid", &message)
        }
        other => other.into(),
    })
}

fn ensure_project_owns_proposal(
    state: &AppState,
    project_id: &str,
    proposal_id: &str,
) -> ApiResult<()> {
    let existing = map_core(state.core.project_rule_proposal(proposal_id))?;
    if existing.project_id != project_id {
        return Err(ApiFailure::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "rule proposal not found",
        ));
    }
    Ok(())
}

async fn list(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let proposals = map_core(state.core.list_project_rule_proposals(&project_id))?;
    Ok(Json(RuleProposalListView {
        project_id,
        proposals,
    }))
}

/// Human-only proposal endpoint (`Person` + `ENFORCED` + `local_only`).
///
/// Accepts explicit human-supplied provenance references (`source_failure_id`,
/// `source_evidence_ref`, `human_correction_id`) which `Core::propose_project_rule_from_correction`
/// validates for project ownership, non-empty clean secret-free IDs, scope normalization, expiry,
/// and authority-escalation refusal. Automated non-human triggers are refused by `Person` +
/// `STATE_CHANGING` and must resolve backing task/lesson records in Core before proposing.
async fn propose(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<ProposeRuleBody>,
) -> ApiResult<impl IntoResponse> {
    let now = now_ms();
    let expires_at_ms = body
        .expires_at_ms
        .unwrap_or_else(|| now.saturating_add(DEFAULT_EXPIRY_WINDOW_MS));
    let created = map_core(state.core.propose_project_rule_from_correction(
        ProposeProjectRuleRequest {
            project_id,
            source_failure_id: body.source_failure_id,
            source_evidence_ref: body.source_evidence_ref,
            human_correction_id: body.human_correction_id,
            correction_text: body.correction_text,
            scope_pattern: body.scope_pattern,
            expires_at_ms,
            now_ms: Some(now),
        },
    ))?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn approve(
    State(state): State<AppState>,
    Path((project_id, proposal_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<RevBody>,
) -> ApiResult<impl IntoResponse> {
    ensure_project_owns_proposal(&state, &project_id, &proposal_id)?;
    let updated = map_core(state.core.approve_proposed_rule(
        &proposal_id,
        PERSON_REVIEWER,
        body.rev,
        now_ms(),
    ))?;
    Ok(Json(updated))
}

async fn reject(
    State(state): State<AppState>,
    Path((project_id, proposal_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<ReasonRevBody>,
) -> ApiResult<impl IntoResponse> {
    ensure_project_owns_proposal(&state, &project_id, &proposal_id)?;
    let updated = map_core(state.core.reject_proposed_rule(
        &proposal_id,
        PERSON_REVIEWER,
        body.reason.as_deref(),
        body.rev,
        now_ms(),
    ))?;
    Ok(Json(updated))
}

async fn disable(
    State(state): State<AppState>,
    Path((project_id, proposal_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<ReasonRevBody>,
) -> ApiResult<impl IntoResponse> {
    ensure_project_owns_proposal(&state, &project_id, &proposal_id)?;
    let updated = map_core(state.core.retire_proposed_rule(
        &proposal_id,
        PERSON_REVIEWER,
        body.reason.as_deref(),
        body.rev,
        now_ms(),
    ))?;
    Ok(Json(updated))
}
