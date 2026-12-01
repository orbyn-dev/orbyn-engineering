//! The agent-device permission routes (H27, docs/devices.md).
//!
//! The shim's two routes sit outside the service credential and read a distinct
//! `x-orbyn-agent-token` header, which resolves to the run's thread. The person's
//! answer, switch and revoke routes are ordinary `Person` routes.

use std::collections::BTreeMap;

use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use orbyn_contracts::{
    AgentAccessSetting, AgentAccessState, AgentDeviceAnswer, AgentDeviceOpened,
    AgentDeviceRequestInput, AgentDeviceState, AgentGrantPause,
};
use orbyn_core::governance::approvals::{DeviceAsk, RunScope};
use serde::Deserialize;
use serde_json::json;

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState, LOCAL_USER};

/// The header a shim presents. It is the per-run MCP token, never a service or
/// person credential.
pub const AGENT_TOKEN_HEADER: &str = "x-orbyn-agent-token";
/// The largest body either shim route accepts.
const MAX_BODY: usize = 8 * 1024;
/// The longest agent label a request may carry. The value is display-only.
const MAX_AGENT: usize = 120;

/// The two token routes, merged outside `protected` so `require_auth` never sees
/// the agent header.
pub fn agent_routes() -> Router<AppState> {
    Router::new()
        .route("/api/devices/agent-access/requests", post(open_request))
        .route(
            "/api/devices/agent-access/requests/{id}",
            get(request_state),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

/// The person's routes, merged inside the protected router.
pub fn person_routes() -> Router<AppState> {
    Router::new()
        .route("/api/devices/agent-access", put(set_access))
        .route(
            "/api/devices/agent-access/requests/{id}/answer",
            post(answer_request),
        )
        .route("/api/devices/agent-access/grant", delete(revoke_grant))
        .route("/api/devices/agent-access/grant/paused", put(pause_grant))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

async fn open_request(
    State(state): State<AppState>,
    AgentScope(scope): AgentScope,
    ApiJson(body): ApiJson<AgentDeviceRequestInput>,
) -> ApiResult<Json<AgentDeviceOpened>> {
    let agent = body.agent.trim();
    if agent.is_empty() || agent.chars().count() > MAX_AGENT {
        return Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "The agent name is not valid.",
        ));
    }
    let opened = state
        .core
        .open_agent_device_request(
            &scope,
            DeviceAsk {
                device_id: body.device,
                agent: agent.to_owned(),
            },
        )
        .await?;
    Ok(Json(AgentDeviceOpened {
        id: opened.id,
        status: opened.status,
    }))
}

async fn request_state(
    State(state): State<AppState>,
    AgentScope(scope): AgentScope,
    Path(id): Path<String>,
) -> ApiResult<Json<AgentDeviceState>> {
    // The denial's words are returned only for a request of the caller's own
    // thread (the core refuses any other) and only on the first read.
    let answer = state
        .core
        .poll_agent_device_request(&id, &scope.thread_id, orbyn_core::devices::LONG_POLL)
        .await?;
    Ok(Json(answer))
}

async fn answer_request(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<AgentDeviceAnswer>,
) -> ApiResult<Json<AgentAccessState>> {
    let reply = body.reply.filter(|reply| !reply.trim().is_empty());
    if reply
        .as_deref()
        .is_some_and(|reply| reply.chars().count() > 2000)
    {
        return Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "The reply is too long.",
        ));
    }
    let answer = state
        .core
        .decide_agent_device_request(&id, body.decision, reply, LOCAL_USER)
        .await?;
    Ok(Json(answer))
}

#[derive(Deserialize)]
struct AccessQuery {
    project: Option<String>,
}

async fn set_access(
    State(state): State<AppState>,
    Query(query): Query<AccessQuery>,
    ApiJson(body): ApiJson<AgentAccessSetting>,
) -> ApiResult<Json<AgentAccessState>> {
    let values = BTreeMap::from([("enable_agent_device_access".to_owned(), json!(body.enabled))]);
    state
        .core
        .set_preferences(query.project.as_deref(), &values)?;
    // The switch is the permission: turning it off clears every grant it made.
    if !body.enabled && query.project.is_none() {
        state.core.clear_agent_device_access(LOCAL_USER)?;
    }
    Ok(Json(
        state
            .core
            .agent_access_state(query.project.as_deref())
            .await?,
    ))
}

#[derive(Deserialize)]
struct RevokeQuery {
    project: Option<String>,
    thread: Option<String>,
    device: Option<String>,
}

async fn revoke_grant(
    State(state): State<AppState>,
    Query(query): Query<RevokeQuery>,
) -> ApiResult<Json<AgentAccessState>> {
    state.core.revoke_agent_device_grants(
        query.thread.as_deref(),
        query.device.as_deref(),
        LOCAL_USER,
    )?;
    Ok(Json(
        state
            .core
            .agent_access_state(query.project.as_deref())
            .await?,
    ))
}

/// The person takes a device over from the agent that holds a grant for it, or hands it back. The grant stays.
async fn pause_grant(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<AgentGrantPause>,
) -> ApiResult<Json<AgentAccessState>> {
    Ok(Json(
        state
            .core
            .set_agent_device_paused(&body.thread, &body.device, body.paused, LOCAL_USER)
            .await?,
    ))
}

/// The token extractor runs before the body, so a missing token answers 401
/// even when the body is absent or wrong.
struct AgentScope(RunScope);

impl FromRequestParts<AppState> for AgentScope {
    type Rejection = ApiFailure;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        agent_scope(state, &parts.headers).map(Self)
    }
}

/// The run this request's token belongs to. A missing or unknown token is a 401
/// and never falls back to the service token or a person session.
fn agent_scope(state: &AppState, headers: &HeaderMap) -> ApiResult<RunScope> {
    let token = headers
        .get(AGENT_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            ApiFailure::new(
                StatusCode::UNAUTHORIZED,
                "agent_token_required",
                "This route needs an agent token.",
            )
        })?;
    state.core.mcp.scope(token).ok_or_else(|| {
        ApiFailure::new(
            StatusCode::UNAUTHORIZED,
            "unknown_agent_token",
            "This agent session has ended.",
        )
    })
}
