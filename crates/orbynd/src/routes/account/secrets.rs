//! Settings › Secrets: which values are hidden, the person's own patterns and the projects whose
//! agents read values as they are. Local to this computer; the account's settings sync never
//! reads or writes it.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Request, State};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use orbyn_contracts::{
    RedactionFormatChange, RedactionPatternInput, RedactionPatternTestInput,
    RedactionProjectChange, RedactionSurfaceChange,
};
use orbyn_core::CoreError;

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState, LOCAL_USER, QueryMap};

pub fn routes(state: AppState) -> Router<AppState> {
    // Turning redaction off is the person's answer at this computer: a remote viewer reads the list and tries
    // a pattern, and can neither change anything nor read a pattern's text (the same rule as the account's and Crew's writes).
    let writes = Router::new()
        .route("/api/settings/secrets/surfaces", put(surfaces))
        .route("/api/settings/secrets/formats/{id}", put(format))
        .route("/api/settings/secrets/projects/{id}", put(project))
        .route("/api/settings/secrets/patterns", post(add_pattern))
        // A pattern's text can be a secret itself, so a remote viewer does not read it either.
        .route(
            "/api/settings/secrets/patterns/{id}",
            get(read_pattern).put(edit_pattern).delete(delete_pattern),
        )
        .route_layer(from_fn_with_state(state, local_only));
    Router::new()
        .route("/api/settings/secrets", get(read))
        .route("/api/settings/secrets/ledger", get(ledger))
        .route("/api/settings/secrets/patterns/test", post(test_pattern))
        .merge(writes)
}

async fn local_only(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiFailure> {
    if state.remote {
        return Err(ApiFailure::forbidden(
            "local_only",
            "Do this from the computer the app runs on.",
        ));
    }
    Ok(next.run(request).await)
}

async fn read_pattern(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.redaction_pattern(&id)?))
}

async fn read(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.redaction_settings()?))
}

fn number(query: &QueryMap, name: &str) -> Result<Option<u32>, CoreError> {
    query
        .0
        .get(name)
        .map(|text| {
            text.parse::<u32>()
                .map_err(|_| CoreError::Invalid(format!("{name} is a whole number")))
        })
        .transpose()
}

/// Read-only redaction ledger: Crew ledger rows and `redaction.*` settings changes, never raw secrets.
async fn ledger(State(state): State<AppState>, query: QueryMap) -> ApiResult<impl IntoResponse> {
    let thread_id = query.0.get("thread_id").map(String::as_str);
    let limit = number(&query, "limit")?;
    let offset = number(&query, "offset")?;
    Ok(Json(state.core.redaction_ledger(thread_id, limit, offset)?))
}

async fn surfaces(
    State(state): State<AppState>,
    ApiJson(change): ApiJson<RedactionSurfaceChange>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.change_redaction_surfaces(LOCAL_USER, &change)?,
    ))
}

async fn format(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(change): ApiJson<RedactionFormatChange>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.change_redaction_format(
        LOCAL_USER,
        &id,
        change.enabled,
    )?))
}

async fn project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(change): ApiJson<RedactionProjectChange>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.change_redaction_project(
        LOCAL_USER,
        &id,
        change.redaction,
    )?))
}

async fn add_pattern(
    State(state): State<AppState>,
    ApiJson(input): ApiJson<RedactionPatternInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .save_redaction_pattern(LOCAL_USER, None, &input)?,
    ))
}

async fn edit_pattern(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(input): ApiJson<RedactionPatternInput>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.save_redaction_pattern(
        LOCAL_USER,
        Some(&id),
        &input,
    )?))
}

async fn delete_pattern(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.delete_redaction_pattern(LOCAL_USER, &id)?))
}

async fn test_pattern(
    State(state): State<AppState>,
    ApiJson(input): ApiJson<RedactionPatternTestInput>,
) -> impl IntoResponse {
    Json(state.core.test_redaction_pattern(&input))
}
