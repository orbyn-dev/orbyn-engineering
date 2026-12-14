//! Asset URLs: the one route behind `assets.createUrl` (parity R2). It adds no
//! store and mints no second identity; it names the route an attachment or render
//! owner already serves, under that owner's own auth and deletion rules.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use orbyn_contracts::{AssetResource, AssetUrl};

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/assets/url", post(create_url))
}

/// `POST /api/assets/url`: the existing content route for an attachment or render.
/// A deleted or unknown id is `404`; a render named with another thread's id is not
/// found in that thread's folder, as on the page route.
async fn create_url(
    State(state): State<AppState>,
    ApiJson(resource): ApiJson<AssetResource>,
) -> ApiResult<Json<AssetUrl>> {
    let url = match resource {
        AssetResource::Attachment { id } => state.core.attachment_url(&id)?,
        AssetResource::Render { thread_id, id } => state.core.render_url(&thread_id, &id)?,
    };
    Ok(Json(AssetUrl { url }))
}
