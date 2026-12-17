//! Provider executable location and the person's executable override. Reads are Local;
//! writes are the person's and local to this computer.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, put};
use orbyn_contracts::ProviderExecutableRequest;

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes(state: AppState) -> Router<AppState> {
    let writes = Router::new()
        .route(
            "/api/engines/{id}/executable",
            put(set_executable).delete(clear_executable),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only));
    Router::new()
        .route("/api/engines/{id}/executable", get(read_executable))
        .merge(writes)
        .route_layer(from_fn_with_state(state, redact_errors))
}

async fn read_executable(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.provider_executable(&id).await?))
}

async fn set_executable(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProviderExecutableRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.put_provider_executable(&id, &request).await?,
    ))
}

async fn clear_executable(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.delete_provider_executable(&id).await?))
}

#[cfg(test)]
#[path = "provider_executable_tests.rs"]
mod tests;
