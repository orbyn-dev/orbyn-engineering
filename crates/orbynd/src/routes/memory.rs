//! Persistent memory routes (`GET/POST /api/memory`, `GET/PATCH/DELETE /api/memory/{id}`,
//! `POST /api/memory/{id}/approve`, `POST /api/memory/{id}/restore`).
//!
//! Reads stay `Local`. Every write, approval, forget and restore is a `Person` route (`classes.rs`).

use axum::Json;
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_contracts::{CreateMemoryInput, MemoryScope, UpdateMemoryInput};
use orbyn_core::memory::MemoryFilter;
use serde::Deserialize;

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/memory", get(list).post(create))
        .route("/api/memory/{id}", get(one).patch(update).delete(remove))
        .route("/api/memory/{id}/approve", post(approve))
        .route("/api/memory/{id}/restore", post(restore))
}

#[derive(Deserialize)]
struct ListQuery {
    scope: Option<MemoryScope>,
    project_id: Option<String>,
    saved_by: Option<String>,
    q: Option<String>,
}

type QueryArg<T> = Result<Query<T>, QueryRejection>;

fn read_query<T>(query: QueryArg<T>) -> ApiResult<T> {
    query.map(|Query(value)| value).map_err(|_| {
        ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "the query is not valid",
        )
    })
}

async fn list(
    State(state): State<AppState>,
    query: QueryArg<ListQuery>,
) -> ApiResult<impl IntoResponse> {
    let query = read_query(query)?;
    let filter = MemoryFilter {
        scope: query.scope,
        project_id: query.project_id.filter(|value| !value.trim().is_empty()),
        saved_by: query.saved_by.filter(|value| !value.trim().is_empty()),
        q: query.q,
    };
    Ok(Json(state.core.list_memories(filter)?))
}

async fn one(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.get_memory(&id)?))
}

async fn create(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<CreateMemoryInput>,
) -> ApiResult<impl IntoResponse> {
    Ok((StatusCode::CREATED, Json(state.core.create_memory(&body)?)))
}

async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<UpdateMemoryInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.update_memory(&id, &body)?))
}

async fn approve(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.approve_memory(&id)?))
}

async fn remove(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    state.core.discard_memory(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.restore_memory(&id)?))
}
