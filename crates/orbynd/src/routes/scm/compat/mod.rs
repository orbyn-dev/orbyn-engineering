//! Cross-repository compatibility matrix routes (docs/multi-repo.md).

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts::{CreateCompatMatrix, UpdateCompatMatrix};

use crate::http::{ApiJson, ApiResult, AppState};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/projects/{id}/compat", get(list).post(create))
        .route(
            "/api/projects/{id}/compat/{matrix_id}",
            get(get_one).delete(remove),
        )
        .route("/api/projects/{id}/compat/{matrix_id}/run", post(run))
        .route("/api/projects/{id}/compat/{matrix_id}/update", post(update))
        .route("/api/projects/{id}/compat/{matrix_id}/cancel", post(cancel))
}

async fn list(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.list_compat_matrices(&id)?))
}

async fn create(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<CreateCompatMatrix>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.create_compat_matrix(&id, body).await?))
}

async fn get_one(
    State(state): State<AppState>,
    Path((id, matrix_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.get_compat_matrix(&id, &matrix_id)?))
}

async fn run(
    State(state): State<AppState>,
    Path((id, matrix_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.run_compat_matrix(&id, &matrix_id).await?))
}

async fn update(
    State(state): State<AppState>,
    Path((id, matrix_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<UpdateCompatMatrix>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .update_compat_matrix(&id, &matrix_id, body)
            .await?,
    ))
}

async fn cancel(
    State(state): State<AppState>,
    Path((id, matrix_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.cancel_compat_matrix(&id, &matrix_id).await?,
    ))
}

async fn remove(
    State(state): State<AppState>,
    Path((id, matrix_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    state.core.delete_compat_matrix(&id, &matrix_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
