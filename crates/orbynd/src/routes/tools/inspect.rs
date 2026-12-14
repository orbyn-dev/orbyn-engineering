//! Local artifact metadata inspection (`POST /api/tools/inspect-artifact`).

use axum::Json;
use axum::Router;
use axum::response::IntoResponse;
use axum::routing::post;
use orbyn_contracts::InspectArtifactRequest;
use orbyn_core::CoreError;
use orbyn_core::tools::inspect_artifact::inspect_local_file;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/tools/inspect-artifact", post(inspect_artifact))
}

async fn inspect_artifact(
    ApiJson(body): ApiJson<InspectArtifactRequest>,
) -> ApiResult<impl IntoResponse> {
    let path = body.path;
    let inspection = tokio::task::spawn_blocking(move || inspect_local_file(&path))
        .await
        .map_err(|_| CoreError::Internal("artifact inspection task ended unexpectedly".into()))??;
    Ok(Json(inspection))
}
