//! Local encrypted Vault routes (#4638): 100% local, zero cloud sync.
//! `GET /api/vault/items` returns masked previews only; mutations and reveal are `Person` + `local_only`.

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use orbyn_contracts::{VaultCreateItemInput, VaultItemCategory, VaultUpdateItemInput};
use orbyn_core::CoreError;

use super::engine_credentials::local_only;
use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER, QueryMap};

pub fn routes(state: AppState) -> Router<AppState> {
    let person_local = Router::new()
        .route("/api/vault/items", post(create))
        .route("/api/vault/items/{id}", patch(update).delete(delete))
        .route("/api/vault/items/{id}/reveal", post(reveal))
        .route_layer(from_fn_with_state(state, local_only));
    Router::new()
        .route("/api/vault/items", get(list))
        .merge(person_local)
}

async fn list(State(s): State<AppState>, q: QueryMap) -> ApiResult<impl IntoResponse> {
    let cat = match q.0.get("category").map(String::as_str) {
        None | Some("" | "all") => None,
        Some(raw) => Some(VaultItemCategory::parse(raw).ok_or_else(|| {
            CoreError::Invalid(format!("category: unknown vault category '{raw}'."))
        })?),
    };
    let proj =
        q.0.get("project_id")
            .map(String::as_str)
            .filter(|v| !v.is_empty());
    Ok(Json(s.core.vault().list(cat, proj)?))
}

async fn create(
    State(s): State<AppState>,
    ApiJson(i): ApiJson<VaultCreateItemInput>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(s.core.vault().create(LOCAL_USER, &i)?),
    ))
}

async fn update(
    State(s): State<AppState>,
    Path(id): Path<String>,
    ApiJson(i): ApiJson<VaultUpdateItemInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(s.core.vault().update(LOCAL_USER, &id, &i)?))
}

async fn delete(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<impl IntoResponse> {
    if !s.core.vault().delete(LOCAL_USER, &id)? {
        return Err(CoreError::NotFound(format!("vault item {id}")).into());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn reveal(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<impl IntoResponse> {
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(s.core.vault().reveal(LOCAL_USER, &id)?),
    ))
}
