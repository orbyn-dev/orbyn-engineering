//! Plugin catalog, Computer Use configuration/grants/history, and Streaming Voice endpoints.

mod voice;
mod voice_live;
mod voice_models;
pub(super) use voice::voice_frames;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use orbyn_contracts::{
    ComputerUseConfig, PluginToggleRequest, UpsertAppConsentGrantRequest, VoiceConfig,
};
use orbyn_core::governance::computer::HelperPermissionPane;
use serde::Deserialize;
use serde_json::json;

use crate::http::{ApiJson, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/plugins", get(overview))
        .route("/api/plugins/{id}", put(toggle_plugin))
        .route(
            "/api/computer/config",
            get(computer_config).put(set_computer_config),
        )
        .route("/api/computer/permissions", get(computer_permissions))
        .route(
            "/api/computer/permissions/open",
            post(open_computer_permission_pane),
        )
        .route(
            "/api/computer/helper/restart",
            post(restart_computer_helper),
        )
        .route("/api/computer/apps", get(list_computer_apps))
        .route(
            "/api/computer/grants",
            get(list_computer_grants).put(upsert_computer_grant),
        )
        .route(
            "/api/computer/grants/{app_id}",
            delete(delete_computer_grant),
        )
        .route("/api/computer/history", get(computer_history))
        .route("/api/voice/config", get(voice_config).put(set_voice_config))
        .route(
            "/api/voice/config/chief",
            axum::routing::put(set_voice_config),
        )
        .route("/api/voice/status", get(voice_status))
        .route("/api/voice/catalog", get(voice::voice_catalog))
        .route("/api/voice/preview", post(voice::voice_preview))
        .route("/api/voice/refine", post(voice::voice_refine))
        .route("/api/voice/models", get(voice_models::voice_models))
        .route(
            "/api/voice/models/download",
            post(voice_models::voice_models_download),
        )
        .route("/api/voice/stream", get(voice::voice_stream))
        .route("/api/voice/start", post(voice::voice_start))
        .route("/api/voice/stop", post(voice::voice_stop))
        .route("/api/voice/tts/stop", post(voice::voice_tts_stop))
        .route("/api/voice/live/chief-model", get(voice::chief_model))
        .route("/api/voice/live/status", get(voice::voice_live_status))
        .route("/api/voice/live/stream", get(voice_live::voice_live_stream))
        .route("/api/voice/live/start", post(voice::voice_live_start))
        .route(
            "/api/voice/live/start-session",
            post(voice::voice_live_start_session),
        )
        .route("/api/voice/live/stop", post(voice::voice_live_stop))
        .route(
            "/api/voice/live/stop-session",
            post(voice::voice_live_stop_session),
        )
        .route("/api/voice/live/mute", post(voice_live::voice_live_mute))
        .route(
            "/api/voice/live/interrupt",
            post(voice_live::voice_live_interrupt),
        )
        .route(
            "/api/voice/live/tts-pause",
            post(voice_live::voice_live_tts_pause),
        )
        .route(
            "/api/voice/live/tts-resume",
            post(voice_live::voice_live_tts_resume),
        )
        .route(
            "/api/voice/live/transcript",
            post(voice_live::voice_live_transcript),
        )
        .route("/api/voice/live/audio", post(voice_live::voice_live_audio))
}

async fn overview(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.plugins_overview()?))
}

async fn toggle_plugin(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<PluginToggleRequest>,
) -> ApiResult<impl IntoResponse> {
    let plugin = state.core.toggle_plugin(&id, body)?;
    if plugin.id == "computer_use" && !plugin.enabled {
        // Do not answer a disabling toggle while an action that passed the gate is still
        // dispatching input; the pause UI confirms takeover from this response.
        state.core.computer.wait_for_idle().await;
    }
    Ok(Json(plugin))
}

async fn computer_config(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.computer_use_config()?))
}

async fn set_computer_config(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<ComputerUseConfig>,
) -> ApiResult<impl IntoResponse> {
    let saved = state.core.set_computer_use_config(body)?;
    if !saved.enabled {
        // Pause/resume confirm from this response. Wait for any action that already passed
        // its final gate to finish so input cannot be injected after takeover is confirmed.
        state.core.computer.wait_for_idle().await;
    }
    Ok(Json(saved))
}

async fn computer_permissions(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.core.computer_permissions().await)
}

#[derive(Deserialize)]
struct OpenPermissionPaneRequest {
    pane: HelperPermissionPane,
}

async fn open_computer_permission_pane(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<OpenPermissionPaneRequest>,
) -> ApiResult<impl IntoResponse> {
    state.core.open_computer_permission_pane(body.pane).await?;
    Ok(Json(json!({ "ok": true, "pane": body.pane })))
}

async fn restart_computer_helper(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.restart_computer_helper().await?))
}

async fn list_computer_apps(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.list_computer_apps().await?))
}

async fn list_computer_grants(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.list_computer_grants()?))
}

async fn upsert_computer_grant(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<UpsertAppConsentGrantRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.upsert_computer_grant(body)?))
}

async fn delete_computer_grant(
    State(state): State<AppState>,
    Path(app_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let deleted = state.core.delete_computer_grant(&app_id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

#[derive(Deserialize)]
struct HistoryQuery {
    thread_id: Option<String>,
    limit: Option<u32>,
}

async fn computer_history(
    State(state): State<AppState>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.list_computer_history(
        query.thread_id.as_deref(),
        query.limit.unwrap_or(100),
    )?))
}

async fn voice_config(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.voice_config()?))
}

async fn set_voice_config(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<VoiceConfig>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.set_voice_config(body)?))
}

async fn voice_status(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    let mut status = state.core.voice_status()?;
    if state.remote {
        // A remote viewer cannot call local-only voice operations.
        status.capabilities = None;
    }
    Ok(Json(status))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_core::{Core, CoreConfig};
    use serde_json::json;

    use crate::http::{AppState, access::Access};
    use crate::routes::fixture::{Server, TempDir};
    use crate::routes::router;

    #[tokio::test]
    async fn computer_helper_routes_enforce_person_key_and_validate_pane() {
        let folder = TempDir::new("orbynd-plugins-helper");
        let mut cfg = CoreConfig::new(folder.path().to_owned(), "http://127.0.0.1:1".into());
        cfg.engines.lookup_latest = false;
        let app = router(AppState {
            core: Arc::new(Core::open(cfg).unwrap()),
            claude_auth: Arc::new(
                orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
            ),
            access: Arc::new(Access::new("tok", vec![], None).with_person_key(Some("pkey"))),
            remote: false,
            ui_dir: None,
            images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
        });
        let served = Server::start(app, folder);
        let base = format!("http://127.0.0.1:{}", served.port());
        let http = reqwest::Client::new();
        let cases = [
            (
                "/api/computer/permissions/open",
                None,
                json!({"pane": "accessibility"}),
                403,
            ),
            ("/api/computer/helper/restart", None, json!({}), 403),
            (
                "/api/computer/permissions/open",
                Some("pkey"),
                json!({"pane": "bad"}),
                400,
            ),
            (
                "/api/computer/permissions/open",
                Some("pkey"),
                json!({"pane": "accessibility"}),
                422,
            ),
            ("/api/computer/helper/restart", Some("pkey"), json!({}), 422),
        ];
        for (path, key, body, want) in cases {
            let mut req = http
                .post(format!("{base}{path}"))
                .bearer_auth("tok")
                .json(&body);
            if let Some(k) = key {
                req = req.header("x-orbyn-person", k);
            }
            assert_eq!(req.send().await.unwrap().status().as_u16(), want, "{path}");
        }
    }
}
