//! Settings: preferences, keybindings, server information and the environment (diagnostics, storage and dependency health).

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use orbyn_contracts::{
    KeybindingReset, KeybindingRule, OtlpCheck, ResetAppRequest, ServerInfo, ServerSettings,
    SetPreferences,
};
use serde::Deserialize;

use crate::http::{ApiFailure, ApiJson, ApiResult, AppState, LOCAL_USER};

pub fn routes(state: AppState) -> Router<AppState> {
    let local_writes = Router::new()
        .route(
            "/api/diagnostics/storage-hygiene/prune",
            post(prune_storage_hygiene),
        )
        .route_layer(from_fn_with_state(state, local_only));
    Router::new()
        .route("/api/info", get(info))
        .route("/api/network", get(network_requests))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/settings/reset-app", post(reset_app))
        .route("/api/settings/preferences/query", post(scoped_preferences))
        .route("/api/settings/preferences", put(change_scoped_preferences))
        .route("/api/preferences", get(preferences).put(set_preferences))
        .route(
            "/api/projects/{id}/preferences",
            put(set_project_preferences),
        )
        .route("/api/keybindings", get(keybindings).post(save_keybinding))
        .route("/api/keybindings/reset", post(reset_keybinding))
        .route("/api/diagnostics", get(diagnostics))
        .route("/api/diagnostics/host", get(host_resources))
        .route("/api/diagnostics/processes/history", get(process_history))
        .route("/api/diagnostics/storage-hygiene", get(storage_hygiene))
        .route("/api/diagnostics/telemetry", get(telemetry_history))
        .route("/api/diagnostics/telemetry/retry", post(telemetry_retry))
        .route("/api/diagnostics/trace", get(trace_diagnostics))
        .route("/api/diagnostics/repair", post(repair_database))
        .route("/api/diagnostics/processes/{pid}/stop", post(stop_process))
        .route(
            "/api/diagnostics/processes/{pid}/pause",
            post(pause_process),
        )
        .route(
            "/api/diagnostics/processes/{pid}/resume",
            post(resume_process),
        )
        .route("/api/diagnostics/otlp", post(check_otlp))
        .route(
            "/api/storage/cleanup",
            get(cleanup_report).post(storage_cleanup),
        )
        .route("/api/storage/cleanup/preview", get(storage_preview))
        .route("/api/health/dependencies", get(dependency_health))
        .merge(local_writes)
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

async fn info(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let label = state.core.environment_label();
    let tag = crate::http::etag::weak_etag(&format!(
        "info:{}:{}:{}:{}:{}:{label}",
        state.core.store_epoch(),
        state.core.store_write_revision(),
        state.remote,
        state.core.config.crew_preview,
        super::stream_mux::VERSION,
    ));
    if crate::http::etag::matches_if_none_match(&headers, &tag) {
        return crate::http::etag::with_weak_etag(StatusCode::NOT_MODIFIED.into_response(), &tag);
    }
    let body = Json(ServerInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        remote: state.remote,
        platform: std::env::consts::OS.to_owned(),
        environment_label: label,
        // A storage error leaves the theme unpublished rather than failing /api/info.
        environment_theme: state.core.environment_theme().ok().flatten(),
        channel: Some(orbyn_core::settings::environment::release_channel()),
        environment_icon: state.core.environment_icon().ok().flatten(),
        database_upgrade: state.core.database_upgrade(),
        database_quarantine: state.core.database_quarantine(),
        crew_preview: state.core.config.crew_preview.then_some(true),
        stream: Some(super::stream_mux::VERSION),
    });
    crate::http::etag::with_weak_etag(body.into_response(), &tag)
}

async fn network_requests(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.network_requests()?))
}

async fn scoped_preferences(
    State(state): State<AppState>,
    ApiJson(query): ApiJson<orbyn_contracts::ScopedPreferencesQuery>,
) -> ApiResult<impl IntoResponse> {
    let (_, body) = state.core.scoped_preferences_encoded(&query).await?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        body,
    ))
}

async fn change_scoped_preferences(
    State(state): State<AppState>,
    ApiJson(change): ApiJson<orbyn_contracts::ScopedPreferencesChange>,
) -> ApiResult<impl IntoResponse> {
    let (_, body) = state
        .core
        .change_scoped_preferences_encoded(&change)
        .await?;
    if change
        .edits
        .contains_key(orbyn_core::agents::engines::instances::PREFERENCE)
    {
        state.core.engines.instances_changed().await;
    }
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        body,
    ))
}

async fn preferences(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let project = query.get("project_id").map(String::as_str);
    Ok(Json(state.core.preferences(project)?))
}

async fn set_preferences(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<SetPreferences>,
) -> ApiResult<impl IntoResponse> {
    state.core.set_preferences(None, &body.values)?;
    if body
        .values
        .contains_key(orbyn_core::agents::engines::instances::PREFERENCE)
    {
        state.core.engines.instances_changed().await;
    }
    Ok(Json(state.core.preferences(None)?))
}

async fn set_project_preferences(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<SetPreferences>,
) -> ApiResult<impl IntoResponse> {
    state.core.project(&id)?;
    state.core.set_preferences(Some(&id), &body.values)?;
    Ok(Json(state.core.preferences(Some(&id))?))
}

async fn keybindings(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.core.keybindings())
}

async fn save_keybinding(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<KeybindingRule>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.save_keybinding(&body)?))
}

async fn reset_keybinding(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<KeybindingReset>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .reset_keybinding(&body.command, body.when.as_deref())?,
    ))
}

async fn diagnostics(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.diagnostics()?))
}

async fn host_resources() -> impl IntoResponse {
    Json(orbyn_core::operations::diagnostics::host_resources())
}

async fn process_history() -> impl IntoResponse {
    Json(orbyn_core::operations::diagnostics::process_history())
}

async fn telemetry_history() -> impl IntoResponse {
    Json(orbyn_core::operations::telemetry_export::export_history())
}

/// Sends the queued telemetry to the saved collector now and answers the history, the same body as the read above.
async fn telemetry_retry() -> impl IntoResponse {
    Json(orbyn_core::operations::telemetry_export::retry_now().await)
}

/// Without `since_minutes`, the newest request timings, newest first: `limit` defaults to 100 and
/// is capped there. With `since_minutes`, the window's summary instead.
async fn trace_diagnostics(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let _ = tokio::task::spawn_blocking({
        let c = state.core.clone();
        move || c.timings.flush()
    })
    .await;
    if !query.contains_key("since_minutes") {
        let limit = query
            .get("limit")
            .and_then(|limit| limit.parse::<usize>().ok())
            .filter(|limit| *limit > 0)
            .unwrap_or(100)
            .min(100);
        let core = state.core.clone();
        let report = tokio::task::spawn_blocking(move || core.recent_requests(limit))
            .await
            .map_err(|error| {
                orbyn_core::CoreError::Internal(format!("The trace read stopped: {error}."))
            })??;
        return Ok(Json(report).into_response());
    }
    let since = match query.get("since_minutes") {
        None => None,
        Some(minutes) => match minutes.parse::<u64>() {
            Ok(minutes) if minutes > 0 && minutes <= 525_600 => {
                Some(std::time::Duration::from_secs(minutes * 60))
            }
            _ => {
                return Err(orbyn_core::CoreError::Invalid(
                    "since_minutes must be a whole number of minutes from 1 to 525600.".into(),
                )
                .into());
            }
        },
    };
    let core = state.core.clone();
    let report = tokio::task::spawn_blocking(move || core.trace_diagnostics(since))
        .await
        .map_err(|error| {
            orbyn_core::CoreError::Internal(format!("The trace read stopped: {error}."))
        })??;
    Ok(Json(report).into_response())
}

async fn stop_process(Path(pid): Path<u32>) -> ApiResult<StatusCode> {
    orbyn_core::operations::diagnostics::stop_process(pid)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ProcessStarted {
    started: u64,
}

fn process_started(body: Result<ApiJson<ProcessStarted>, ApiFailure>) -> ApiResult<ProcessStarted> {
    body.map(|ApiJson(body)| body).map_err(|_| {
        ApiFailure::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "The request body is not valid: the field `started` must be whole seconds.",
        )
    })
}

async fn pause_process(
    Path(pid): Path<u32>,
    body: Result<ApiJson<ProcessStarted>, ApiFailure>,
) -> ApiResult<StatusCode> {
    let body = process_started(body)?;
    orbyn_core::operations::diagnostics::pause_process(pid, body.started)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume_process(
    Path(pid): Path<u32>,
    body: Result<ApiJson<ProcessStarted>, ApiFailure>,
) -> ApiResult<StatusCode> {
    let body = process_started(body)?;
    orbyn_core::operations::diagnostics::resume_process(pid, body.started)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn repair_database(State(state): State<AppState>) -> ApiResult<StatusCode> {
    state.core.repair_database()?;
    Ok(StatusCode::NO_CONTENT)
}

const DEFAULT_STORAGE_HYGIENE_RETENTION_DAYS: u32 = 30;

async fn storage_hygiene(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let retention_days = match query.get("retention_days") {
        None => DEFAULT_STORAGE_HYGIENE_RETENTION_DAYS,
        Some(raw) => raw.parse::<u32>().map_err(|_| {
            orbyn_core::CoreError::Invalid("retention_days must be a whole number >= 1.".into())
        })?,
    };
    let core = state.core.clone();
    let report = tokio::task::spawn_blocking(move || core.preview_storage_hygiene(retention_days))
        .await
        .map_err(|error| {
            orbyn_core::CoreError::Internal(format!("The storage hygiene read stopped: {error}."))
        })??;
    Ok(Json(report))
}

#[derive(Deserialize)]
struct StorageHygienePruneBody {
    retention_days: u32,
    #[serde(default)]
    dry_run: bool,
}

async fn prune_storage_hygiene(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<StorageHygienePruneBody>,
) -> ApiResult<impl IntoResponse> {
    let core = state.core.clone();
    let report = tokio::task::spawn_blocking(move || {
        core.prune_storage_hygiene(body.retention_days, body.dry_run)
    })
    .await
    .map_err(|error| {
        orbyn_core::CoreError::Internal(format!("The storage hygiene prune stopped: {error}."))
    })??;
    Ok(Json(report))
}

async fn check_otlp(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<OtlpCheck>,
) -> impl IntoResponse {
    Json(state.core.check_otlp(&body.url).await)
}

/// The entry kinds a cleanup is limited to: `?kinds=worktree,log` or, on the POST, a JSON
/// body `{"kinds":["worktree"]}`. The body wins. Neither means every kind.
fn cleanup_kinds(
    query: &HashMap<String, String>,
    body: Option<Vec<String>>,
) -> Option<Vec<String>> {
    body.or_else(|| {
        query
            .get("kinds")
            .map(|list| list.split(',').map(|kind| kind.trim().to_owned()).collect())
    })
}

#[derive(serde::Deserialize)]
struct CleanupBody {
    kinds: Option<Vec<String>>,
}

async fn storage_cleanup(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    body: axum::body::Bytes,
) -> ApiResult<impl IntoResponse> {
    let dry_run = query.get("dry_run").is_some_and(|value| value == "true");
    // The web client sends no body, so an empty one is the whole-cleanup request.
    let from_body = if body.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        serde_json::from_slice::<CleanupBody>(&body)
            .map_err(|_| {
                ApiFailure::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_input",
                    "The request body is not valid: `kinds` must be a list of names.",
                )
            })?
            .kinds
    };
    let kinds = cleanup_kinds(&query, from_body);
    Ok(Json(
        state
            .core
            .storage_cleanup(dry_run, kinds.as_deref())
            .await?,
    ))
}

/// The last check at once; `?refresh=1` checks now.
async fn dependency_health(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let refresh = matches!(query.get("refresh").map(String::as_str), Some("1" | "true"));
    Ok(Json(state.core.dependency_health(refresh).await?))
}

async fn storage_preview(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<impl IntoResponse> {
    let kinds = cleanup_kinds(&query, None);
    Ok(Json(state.core.storage_preview(kinds.as_deref()).await?))
}

async fn cleanup_report(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.cleanup_report()?))
}

async fn get_settings(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    crate::http::etag::store_json(&state.core, &headers, "s", || Ok(state.core.settings()?))
}

async fn put_settings(
    State(state): State<AppState>,
    ApiJson(raw): ApiJson<serde_json::Value>,
) -> ApiResult<impl IntoResponse> {
    let Some(object) = raw.as_object() else {
        return Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "Settings must be a JSON object.",
        ));
    };
    for required in ["auto_settle", "snooze_presets", "title_instructions"] {
        if !object.contains_key(required) {
            return Err(ApiFailure::new(
                StatusCode::BAD_REQUEST,
                "invalid_input",
                &format!("Missing required setting field `{required}`."),
            ));
        }
    }
    if let Some(auto_settle) = object
        .get("auto_settle")
        .and_then(serde_json::Value::as_object)
    {
        for required in ["after_days", "on_merge", "keep_pull_requests"] {
            if !auto_settle.contains_key(required) {
                return Err(ApiFailure::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_input",
                    &format!("Missing required auto_settle field `{required}`."),
                ));
            }
        }
    }
    let settings: ServerSettings = crate::http::deserialize_json_value(raw)?;
    state.core.save_settings(&settings, LOCAL_USER)?;
    state.core.updates.invalidate_status();
    Ok(Json(settings))
}

async fn reset_app(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<ResetAppRequest>,
) -> ApiResult<impl IntoResponse> {
    if body.confirm != "RESET" {
        return Err(ApiFailure::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "Type RESET to confirm erasing local app data.",
        ));
    }
    Ok(Json(state.core.reset_app_data().await?))
}
