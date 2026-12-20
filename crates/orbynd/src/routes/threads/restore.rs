use super::{
    ApiJson, ApiResult, AppState, IntoResponse, Json, LOCAL_USER, Path, Router, State, get,
};

pub(super) fn routes() -> Router<AppState> {
    Router::new().route(
        "/api/threads/{id}/worktree/restore",
        get(preview_restore).post(restore_checkout),
    )
}

async fn preview_restore(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.preview_thread_restore(&id).await?))
}

async fn restore_checkout(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(preview): ApiJson<orbyn_contracts::ThreadRestorePreview>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .restore_thread_checkout(&id, &preview, LOCAL_USER)
            .await?,
    ))
}
