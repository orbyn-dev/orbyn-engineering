//! Direct harness provider profile CRUD, explicit connection probes,
//! credential revocation, and effective inherited model resolution.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use orbyn_core::agents::driver::harness::{
    EffectiveScope, HarnessConnectionError, ProbePolicy, UpsertProfileSpec,
};
use serde::Deserialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/harness/profiles",
            get(list_profiles).post(upsert_profile),
        )
        .route("/api/harness/profiles/{id}", delete(delete_profile))
        .route("/api/harness/profiles/{id}/revoke", post(revoke_profile))
        .route("/api/harness/profiles/{id}/test", post(test_profile))
        .route(
            "/api/harness/effective-model",
            get(get_effective_model).put(put_effective_model),
        )
}

#[derive(Debug, Default, Deserialize)]
struct TestProfileRequest {
    #[serde(default)]
    allow_metered_text_probe: bool,
    #[serde(default)]
    allow_metered_tool_probe: bool,
    #[serde(default)]
    cancel: bool,
}

#[derive(Debug, Default, Deserialize)]
struct ScopeParams {
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    schedule_id: Option<String>,
    #[serde(default)]
    worker_preset: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SetEffectiveModelRequest {
    #[serde(flatten)]
    scope: ScopeParams,
    #[serde(default)]
    profile_id: Option<String>,
    #[serde(default)]
    model_override: Option<String>,
}

struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

async fn list_profiles(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let profiles = state
        .core
        .harness_connections
        .list_profiles()
        .map_err(map_error)?;
    Ok(Json(json!({ "profiles": profiles })))
}

async fn upsert_profile(
    State(state): State<AppState>,
    ApiJson(spec): ApiJson<UpsertProfileSpec>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .harness_connections
            .upsert_profile(spec)
            .map_err(map_error)?,
    ))
}

async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state
        .core
        .harness_connections
        .delete_profile(&id)
        .map_err(map_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .harness_connections
            .revoke_profile_credential(&id)
            .map_err(map_error)?,
    ))
}

async fn test_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> ApiResult<impl IntoResponse> {
    let req = if body.iter().all(u8::is_ascii_whitespace) {
        TestProfileRequest::default()
    } else {
        serde_json::from_slice::<TestProfileRequest>(&body).map_err(|_| {
            ApiFailure::new(
                StatusCode::BAD_REQUEST,
                "invalid_input",
                "The request body must be a valid JSON object.",
            )
        })?
    };
    let cancel = CancellationToken::new();
    if req.cancel {
        cancel.cancel();
    }
    let _drop_guard = CancelOnDrop(cancel.clone());
    let policy = ProbePolicy {
        allow_metered_text_probe: req.allow_metered_text_probe,
        allow_metered_tool_probe: req.allow_metered_tool_probe,
        timeout: None,
    };
    Ok(Json(
        state
            .core
            .harness_connections
            .test_profile_connection_with_policy(&id, policy, cancel)
            .await
            .map_err(map_error)?,
    ))
}

async fn get_effective_model(
    State(state): State<AppState>,
    Query(params): Query<ScopeParams>,
) -> ApiResult<impl IntoResponse> {
    let scope = resolve_scope(params)?;
    let effective = state
        .core
        .harness_connections
        .resolve_effective_selection(&scope)
        .map_err(map_error)?;
    Ok(Json(json!({ "scope": scope, "effective": effective })))
}

async fn put_effective_model(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<SetEffectiveModelRequest>,
) -> ApiResult<impl IntoResponse> {
    let scope = resolve_scope(body.scope)?;
    let effective = state
        .core
        .harness_connections
        .set_scope_selection(scope.clone(), body.profile_id, body.model_override)
        .map_err(map_error)?;
    Ok(Json(json!({ "scope": scope, "effective": effective })))
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn resolve_scope(params: ScopeParams) -> ApiResult<EffectiveScope> {
    match (
        non_empty(params.project_id),
        non_empty(params.schedule_id),
        non_empty(params.worker_preset),
    ) {
        (_, Some(_), Some(_)) => Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "Specify either schedule_id or worker_preset, not both.",
        )),
        (Some(project_id), Some(schedule_id), None) => Ok(EffectiveScope::ScheduledTask {
            project_id,
            schedule_id,
        }),
        (None, Some(_), None) => Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "schedule_id requires project_id.",
        )),
        (Some(project_id), None, Some(worker_preset)) => Ok(EffectiveScope::CrewWorker {
            project_id,
            worker_preset,
        }),
        (None, None, Some(_)) => Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "worker_preset requires project_id.",
        )),
        (Some(project_id), None, None) => Ok(EffectiveScope::Project { project_id }),
        (None, None, None) => Ok(EffectiveScope::Global),
    }
}

fn map_error(error: HarnessConnectionError) -> ApiFailure {
    let msg = error.to_string();
    let (status, code) = match error {
        HarnessConnectionError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
        HarnessConnectionError::DuplicateName { .. } => (StatusCode::CONFLICT, "duplicate_name"),
        HarnessConnectionError::InvalidEndpoint(_) => (StatusCode::BAD_REQUEST, "invalid_endpoint"),
        HarnessConnectionError::InvalidModelId(_)
        | HarnessConnectionError::InvalidScope(_)
        | HarnessConnectionError::InvalidCredential(_) => {
            (StatusCode::BAD_REQUEST, "invalid_input")
        }
        HarnessConnectionError::CredentialUnavailable => {
            (StatusCode::SERVICE_UNAVAILABLE, "keychain_unavailable")
        }
        HarnessConnectionError::CredentialBlocked => (StatusCode::CONFLICT, "keychain_blocked"),
        HarnessConnectionError::CredentialStoreFailed => {
            (StatusCode::SERVICE_UNAVAILABLE, "keychain_failed")
        }
        HarnessConnectionError::CredentialRevoked { .. } => {
            (StatusCode::FORBIDDEN, "credential_revoked")
        }
        HarnessConnectionError::EndpointChangedRebindRequired { .. } => {
            (StatusCode::CONFLICT, "rebind_required")
        }
        HarnessConnectionError::Storage(_) => (StatusCode::INTERNAL_SERVER_ERROR, "storage_error"),
    };
    ApiFailure::new(status, code, &msg)
}
