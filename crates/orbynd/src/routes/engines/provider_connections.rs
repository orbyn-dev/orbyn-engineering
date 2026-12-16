//! Connection binding, endpoint rebind and connection test for named provider instances.
//! `GET .../binding` and `POST .../test` are Local reads/probes; `PUT .../endpoint` and
//! `POST .../rebind` are the person's writes and local to this computer. Credentials appear by
//! alias only, never by value.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use orbyn_contracts::{ProviderInstanceEndpointRequest, ProviderInstanceRebindRequest};

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route(
            "/api/settings/provider-instances/{id}/endpoint",
            put(set_endpoint),
        )
        .route(
            "/api/settings/provider-instances/{id}/rebind",
            post(rebind),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route(
            "/api/settings/provider-instances/{id}/binding",
            get(binding),
        )
        .route(
            "/api/settings/provider-instances/{id}/test",
            post(test),
        )
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

async fn binding(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.provider_instance_binding(&id).await?))
}

async fn test(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.test_provider_instance(&id).await?))
}

async fn set_endpoint(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProviderInstanceEndpointRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .set_provider_instance_endpoint(&id, &request)
            .await?,
    ))
}

async fn rebind(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProviderInstanceRebindRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .rebind_provider_instance(&id, &request)
            .await?,
    ))
}

#[cfg(test)]
#[path = "provider_connections_tests.rs"]
mod tests;
