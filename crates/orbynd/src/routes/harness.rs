//! Direct harness provider profile CRUD, write-only OS keychain secret binding,
//! free pre-save model discovery, explicit connection probes, credential
//! revocation, and effective inherited model resolution.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use orbyn_core::agents::driver::harness::{
    DiscoverModelsSpec, EffectiveScope, HarnessConnectionError, ORBYN_HARNESS_ENGINE_ID,
    ProbePolicy, RedactedSecret, UpsertProfileSpec,
};
use serde::Deserialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route("/api/harness/profiles", post(upsert_profile))
        .route("/api/harness/profiles/{id}", delete(delete_profile))
        .route(
            "/api/harness/profiles/{id}/secret",
            put(save_profile_secret),
        )
        .route("/api/harness/profiles/{id}/revoke", post(revoke_profile))
        .route("/api/harness/profiles/{id}/test", post(test_profile))
        .route("/api/harness/discover-models", post(discover_models))
        .route("/api/harness/effective-model", put(put_effective_model))
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route("/api/harness/profiles", get(list_profiles))
        .route("/api/harness/effective-model", get(get_effective_model))
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

#[derive(Debug, Deserialize)]
struct SaveSecretRequest {
    api_key: RedactedSecret,
}

#[derive(Debug, Default, Deserialize)]
struct TestProfileRequest {
    expected: Option<orbyn_core::agents::driver::harness::connections::ProbeBinding>,
    model_id: Option<String>,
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

async fn invalidate_harness_state(state: &AppState) {
    state
        .core
        .engines
        .invalidate_engine_catalog(ORBYN_HARNESS_ENGINE_ID)
        .await;
    state.core.invalidate_readiness(ORBYN_HARNESS_ENGINE_ID);
}

async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, HarnessConnectionError> + Send + 'static,
) -> ApiResult<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(res) => res.map_err(map_error),
        Err(_) => Err(map_error(HarnessConnectionError::CredentialStoreFailed)),
    }
}

async fn list_profiles(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let profiles = run_blocking(move || core.harness_connections.list_profiles()).await?;
    Ok(Json(json!({ "profiles": profiles })))
}

async fn upsert_profile(
    State(state): State<AppState>,
    ApiJson(spec): ApiJson<UpsertProfileSpec>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let profile = run_blocking(move || core.harness_connections.upsert_profile(spec)).await?;
    invalidate_harness_state(&state).await;
    Ok(Json(profile))
}

async fn save_profile_secret(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<SaveSecretRequest>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let profile = run_blocking(move || {
        core.harness_connections
            .save_profile_secret(&id, body.api_key)
    })
    .await?;
    invalidate_harness_state(&state).await;
    Ok(Json(profile))
}

async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let core = state.core.clone();
    run_blocking(move || core.harness_connections.delete_profile(&id)).await?;
    invalidate_harness_state(&state).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let profile =
        run_blocking(move || core.harness_connections.revoke_profile_credential(&id)).await?;
    invalidate_harness_state(&state).await;
    Ok(Json(profile))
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
    let result = state
        .core
        .harness_connections
        .test_bound_model_connection(&id, req.model_id.as_deref(), req.expected, policy, cancel)
        .await
        .map_err(map_error)?;
    invalidate_harness_state(&state).await;
    Ok(Json(result))
}

async fn discover_models(
    State(state): State<AppState>,
    ApiJson(spec): ApiJson<DiscoverModelsSpec>,
) -> ApiResult<impl IntoResponse> {
    let cancel = CancellationToken::new();
    let _drop_guard = CancelOnDrop(cancel.clone());
    let result = state
        .core
        .harness_connections
        .discover_models(spec, cancel)
        .await
        .map_err(map_error)?;
    Ok(Json(result))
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
    invalidate_harness_state(&state).await;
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
        HarnessConnectionError::LocalCredentialCleanup => {
            (StatusCode::SERVICE_UNAVAILABLE, "local_credential_cleanup")
        }
        HarnessConnectionError::LocalCredentialSync => {
            (StatusCode::SERVICE_UNAVAILABLE, "local_credential_sync")
        }
        HarnessConnectionError::LocalCredentialStore => {
            (StatusCode::SERVICE_UNAVAILABLE, "local_credential_store")
        }
        HarnessConnectionError::CredentialUnavailable => {
            (StatusCode::SERVICE_UNAVAILABLE, "keychain_unavailable")
        }
        HarnessConnectionError::CredentialBlocked => (StatusCode::CONFLICT, "keychain_blocked"),
        HarnessConnectionError::KeychainAccessDenied => {
            (StatusCode::CONFLICT, "keychain_access_denied")
        }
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
