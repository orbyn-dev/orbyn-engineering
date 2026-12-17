//! Config ownership for supported harness profiles: read the effective source and overrides,
//! preview, write atomically and reset. Unsupported providers report reopening their native
//! configuration; a write to one is refused. Writes are the person's and local to this computer.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use orbyn_contracts::{
    ProviderConfigPreviewRequest, ProviderConfigResetRequest, ProviderConfigRestoreRequest,
    ProviderConfigWriteRequest,
};

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route("/api/engines/{id}/config", put(write_config))
        .route("/api/engines/{id}/config/reset", post(reset_config))
        .route("/api/engines/{id}/config/restore", post(restore_config))
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route("/api/engines/{id}/config", get(read_config))
        .route("/api/engines/{id}/config/preview", post(preview_config))
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

async fn read_config(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.provider_config(&id).await?))
}

async fn preview_config(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProviderConfigPreviewRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.preview_provider_config(&id, &request).await?,
    ))
}

async fn write_config(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProviderConfigWriteRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.write_provider_config(&id, &request).await?))
}

async fn reset_config(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProviderConfigResetRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.reset_provider_config(&id, &request).await?))
}

async fn restore_config(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProviderConfigRestoreRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.restore_provider_config(&id, &request).await?,
    ))
}

#[cfg(test)]
#[path = "provider_config_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "provider_config_ownership_tests.rs"]
mod ownership_tests;

#[cfg(test)]
#[path = "provider_config_policy_tests.rs"]
mod policy_tests;
