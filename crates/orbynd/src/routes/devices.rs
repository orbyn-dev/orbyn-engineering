//! Devices: the local AVD and simulator list, tool inspection, the read-only agent
//! access state, one device and its actions, and the one agent-device install
//! (docs/devices.md). Reads are local; every write is Person-class.

use axum::body::to_bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::{get, post};
use axum::{Json, Router};
use orbyn_contracts::{
    AgentAccessState, Device, DeviceActionInput, DeviceActionOutput, DeviceDetail, DeviceElements,
    DeviceList, DeviceToolChange, DeviceToolInstallResult, DeviceToolInstallState, DeviceToolList,
    DeviceToolsState, PushOutcome, PushRequest,
};
use orbyn_core::devices::{INVALID_ACTION_MESSAGE, VERSION};
use serde::Deserialize;
use serde_json::json;

use crate::http::{ApiFailure, ApiResult, AppState, LOCAL_USER};

/// The typed action body is at most 4 KiB, before any process can start.
const MAX_ACTION_BODY: usize = 4 * 1024;
/// A push body carries up to 4000 payload characters, which JSON escaping can multiply, so it
/// gets more room than an action; the core still caps the payload itself.
const MAX_PUSH_BODY: usize = 32 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/devices", get(list))
        .route("/api/devices/tools", get(tools))
        .route("/api/devices/tools/agent-device/install", post(install))
        // The literal route is registered before `{id}`, so a device id can never
        // take its place in a client or in a future router change.
        .route("/api/devices/agent-access", get(agent_access))
        .route("/api/devices/{id}", get(detail))
        .route("/api/devices/{id}/actions", post(act))
        .route("/api/devices/{id}/start", post(start))
        .route("/api/devices/{id}/restart", post(restart))
        .route("/api/devices/{id}/shutdown", post(shutdown))
        .route("/api/devices/{id}/tools", get(tools_state).put(change_tool))
        .route("/api/devices/{id}/elements", get(elements))
        .route("/api/devices/{id}/push", post(push))
}

#[derive(Deserialize)]
struct AgentAccessQuery {
    project: Option<String>,
}

async fn agent_access(
    State(state): State<AppState>,
    Query(query): Query<AgentAccessQuery>,
) -> ApiResult<Json<AgentAccessState>> {
    Ok(Json(
        state
            .core
            .agent_access_state(query.project.as_deref())
            .await?,
    ))
}

async fn list(State(state): State<AppState>) -> Json<DeviceList> {
    Json(state.core.devices.list().await)
}

async fn tools(State(state): State<AppState>) -> Json<DeviceToolList> {
    Json(state.core.devices.tools().await)
}

/// The one install Orbyn runs. The person key is checked by the route class
/// before this handler; a second click while one runs is refused by core with 409.
async fn install(State(state): State<AppState>) -> ApiResult<Json<DeviceToolInstallResult>> {
    let (result_state, error, outcome) = match state.core.devices.install(None).await {
        Ok(_) => (DeviceToolInstallState::Done, None, "done"),
        Err(error) if error.status() == 409 => return Err(error.into()),
        Err(error) => (
            DeviceToolInstallState::Failed,
            Some(error.public_message()),
            "failed",
        ),
    };
    state.core.record_user_audit(
        LOCAL_USER,
        "devices.agent_device.install",
        "agent-device",
        "",
        json!({ "version": VERSION, "outcome": outcome }),
    )?;
    Ok(Json(DeviceToolInstallResult {
        state: result_state,
        version: Some(VERSION.to_owned()),
        error,
    }))
}

async fn detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<DeviceDetail>> {
    Ok(Json(state.core.devices.detail(&id).await?))
}

async fn act(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> ApiResult<Json<DeviceActionOutput>> {
    if !json_content_type(request.headers()) {
        return Err(invalid_action());
    }
    let bytes = to_bytes(request.into_body(), MAX_ACTION_BODY)
        .await
        .map_err(|_| invalid_action())?;
    let input: DeviceActionInput = serde_json::from_slice(&bytes).map_err(|_| invalid_action())?;
    if !input.is_valid() {
        return Err(invalid_action());
    }
    Ok(Json(state.core.devices.act(&id, input).await?))
}

/// Boots a simulator from the person's click; empty body, answers the device row. Person-class by the route table.
async fn start(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Device>> {
    let result = state.core.devices.start(&id).await;
    audit_power(&state, "devices.start", &id, &result)?;
    Ok(Json(result?))
}

/// Shuts a simulator down and boots it again. Person-class by the route table.
async fn restart(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Device>> {
    let result = state.core.devices.restart(&id).await;
    audit_power(&state, "devices.restart", &id, &result)?;
    Ok(Json(result?))
}

/// Shuts a booted device down from the person's click; empty body, answers the device row. Person-class by the route table.
async fn shutdown(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Device>> {
    let result = state.core.devices.shutdown(&id).await;
    audit_power(&state, "devices.shutdown", &id, &result)?;
    Ok(Json(result?))
}

/// One audit row per call that reached a listed device: the device id and platform only, no path or tool text.
fn audit_power(
    state: &AppState,
    action: &str,
    id: &str,
    result: &Result<Device, orbyn_core::CoreError>,
) -> ApiResult<()> {
    let Some((platform, _)) = id
        .split_once(':')
        .filter(|(platform, _)| matches!(*platform, "android" | "ios"))
    else {
        return Ok(());
    };
    // A refusal before any device was found (unknown id) starts nothing and records nothing.
    if matches!(result, Err(error) if error.code() == "device_not_found") {
        return Ok(());
    }
    let outcome = if result.is_ok() { "done" } else { "refused" };
    state.core.record_user_audit(
        LOCAL_USER,
        action,
        id,
        "",
        json!({ "device": id, "platform": platform, "outcome": outcome }),
    )?;
    Ok(())
}

/// The device's own tools settings, read back (H26). A Local read.
async fn tools_state(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<DeviceToolsState>> {
    Ok(Json(state.core.devices.tools_state(&id).await?))
}

/// Show elements (H26): the labelled elements on the Android screen now. A Local read; iOS answers `action_unsupported`.
async fn elements(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<DeviceElements>> {
    Ok(Json(state.core.devices.elements(&id).await?))
}

/// One typed change, then the state read back. Person-class by the route table.
async fn change_tool(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> ApiResult<Json<DeviceToolsState>> {
    let change: DeviceToolChange = json_body(request, MAX_ACTION_BODY).await?;
    Ok(Json(state.core.devices.change_tool(&id, change).await?))
}

/// The iOS push. Person-class by the route table.
async fn push(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> ApiResult<Json<PushOutcome>> {
    let body: PushRequest = json_body(request, MAX_PUSH_BODY).await?;
    Ok(Json(state.core.devices.push(&id, body).await?))
}

async fn json_body<T: serde::de::DeserializeOwned>(
    request: Request,
    max: usize,
) -> Result<T, ApiFailure> {
    if !json_content_type(request.headers()) {
        return Err(invalid_action());
    }
    let bytes = to_bytes(request.into_body(), max)
        .await
        .map_err(|_| invalid_action())?;
    serde_json::from_slice(&bytes).map_err(|_| invalid_action())
}

fn invalid_action() -> ApiFailure {
    ApiFailure::new(
        StatusCode::BAD_REQUEST,
        "invalid_action",
        INVALID_ACTION_MESSAGE,
    )
}

/// `application/json`, or an `application/*+json` type.
fn json_content_type(headers: &HeaderMap) -> bool {
    let Some(value) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let essence = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    essence == "application/json"
        || (essence.starts_with("application/") && essence.ends_with("+json"))
}
