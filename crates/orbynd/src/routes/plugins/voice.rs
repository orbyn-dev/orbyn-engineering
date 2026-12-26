//! Streaming Voice runtime endpoints: SSE transcript/status stream and start/stop controls.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::{Stream, StreamExt, stream};
use orbyn_contracts::VoicePreviewRequest;
use orbyn_core::plugins::voice::{LiveTalkerStartRequest, VoiceStartRequest, VoiceStopRequest};
use orbyn_core::{Core, CoreError};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;

use crate::http::{ApiFailure, ApiResult, AppState};

const VOICE_KEEP_ALIVE: Duration = Duration::from_secs(15);

pub(super) async fn voice_stream(
    State(state): State<AppState>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    if state.remote {
        return Err(ApiFailure::forbidden(
            "local_only",
            "Do this from the computer the app runs on.",
        ));
    }
    let frames = voice_frames(&state.core)?.filter_map(|(kind, payload)| async move {
        Event::default().event(kind).json_data(payload).ok().map(Ok)
    });
    Ok(Sse::new(frames).keep_alive(KeepAlive::new().interval(VOICE_KEEP_ALIVE)))
}

/// The standalone route and the window stream must subscribe before reading the status.
pub(in crate::routes) fn voice_frames(
    core: &Core,
) -> Result<impl Stream<Item = (&'static str, Value)> + use<>, CoreError> {
    let rx = core.voice.subscribe();
    let status = serde_json::to_value(core.voice_status()?)?;
    let live = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Ok(payload) = serde_json::to_value(event) {
                        return Some((("transcript", payload), rx));
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Ok(stream::once(async move { ("status", status) }).chain(live))
}

pub(super) async fn voice_start(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: VoiceStartRequest = if body.is_empty() {
        VoiceStartRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|err| CoreError::Invalid(format!("Invalid voice start request: {err}")))?
    };
    Ok(Json(state.core.start_voice(req)?))
}

pub(super) async fn voice_stop(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: VoiceStopRequest = if body.is_empty() {
        VoiceStopRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|err| CoreError::Invalid(format!("Invalid voice stop request: {err}")))?
    };
    Ok(Json(state.core.stop_voice_with_options_async(req).await))
}

#[derive(Default, serde::Deserialize)]
struct VoiceTtsStopRequest {
    #[serde(default)]
    muted: Option<bool>,
}

pub(super) async fn voice_tts_stop(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: VoiceTtsStopRequest = if body.iter().all(u8::is_ascii_whitespace) {
        VoiceTtsStopRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|err| CoreError::Invalid(format!("Invalid voice TTS stop request: {err}")))?
    };
    match req.muted {
        Some(true) => state.core.set_voice_tts_muted(true),
        Some(false) => state.core.set_voice_tts_muted(false),
        None => state.core.stop_voice_tts(),
    }
    Ok(Json(serde_json::json!({
        "stopped": req.muted != Some(false),
        "muted": state.core.is_voice_tts_muted(),
    })))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ChiefModelQuery {
    thread_id: String,
}

pub(super) async fn chief_model(
    State(state): State<AppState>,
    Query(query): Query<ChiefModelQuery>,
) -> ApiResult<impl IntoResponse> {
    if state.remote {
        return Err(ApiFailure::forbidden(
            "local_only",
            "Use the local voice service.",
        ));
    }
    let selection =
        tokio::task::spawn_blocking(move || state.core.voice_chief_model(&query.thread_id))
            .await
            .ok()
            .flatten()
            .ok_or_else(|| CoreError::Invalid("Chief chat model unavailable.".into()))?;
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(selection),
    ))
}

pub(super) async fn voice_live_status(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.live_talker_status()?))
}

pub(super) async fn voice_live_start(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: LiveTalkerStartRequest = if body.is_empty() {
        LiveTalkerStartRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|err| {
            CoreError::Invalid(format!("Invalid live talker start request: {err}"))
        })?
    };
    if req.call_id.is_some()
        || req.expected_routing_mode == Some(orbyn_contracts::VoiceRoutingMode::ChiefChat)
    {
        return Err(
            CoreError::Invalid("Use the guarded Voice Agent start endpoint.".into()).into(),
        );
    }
    Ok(Json(state.core.start_live_talker(req).await?))
}

pub(super) async fn voice_live_start_session(
    State(state): State<AppState>,
    Json(req): Json<LiveTalkerStartRequest>,
) -> ApiResult<impl IntoResponse> {
    if req.call_id.is_none() {
        return Err(CoreError::Invalid("Missing call ID.".into()).into());
    }
    Ok(Json(state.core.start_live_talker(req).await?))
}

pub(super) async fn voice_live_stop(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.stop_live_talker().await))
}

pub(super) async fn voice_live_stop_session(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> ApiResult<impl IntoResponse> {
    let expected = body["expected_session_id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| CoreError::Invalid("Expected a live session ID.".into()))?;
    Ok(Json(state.core.stop_live_talker_session(expected).await))
}

pub(super) async fn voice_catalog(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.voice_catalog()))
}

pub(super) async fn voice_refine(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    if state.remote {
        return Err(ApiFailure::forbidden(
            "local_only",
            "Refine dictation on the computer running the app.",
        ));
    }
    let req = serde_json::from_slice(&body)
        .map_err(|_| CoreError::Invalid("Invalid dictation request.".into()))?;
    Ok(Json(state.core.refine_dictation(req).await))
}

pub(super) async fn voice_preview(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: VoicePreviewRequest = if body.iter().all(u8::is_ascii_whitespace) {
        VoicePreviewRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|err| CoreError::Invalid(format!("Invalid voice preview request: {err}")))?
    };
    let core = std::sync::Arc::clone(&state.core);
    let response = tokio::task::spawn_blocking(move || core.preview_voice(req))
        .await
        .map_err(|err| CoreError::Invalid(format!("Voice preview task failed: {err}")))??;
    Ok(Json(response))
}

#[cfg(test)]
#[tokio::test]
async fn standalone_voice_stream_refuses_remote_and_sends_local_status() {
    use std::sync::Arc;

    use axum::http::StatusCode;

    let folder = crate::routes::fixture::TempDir::new("standalone-voice");
    let core = Core::open(orbyn_core::CoreConfig::new(
        folder.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let access = Arc::new(crate::Access::new("token", vec![], None));
    let mut state = AppState::new(Arc::new(core), access, true, None);
    let mut config = state.core.voice_config().unwrap();
    config.enabled = true;
    state.core.set_voice_config(config).unwrap();
    async fn status(state: &AppState) -> Value {
        let response = super::voice_status(State(state.clone()))
            .await
            .into_response();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }
    assert!(status(&state).await.get("capabilities").is_none());
    let refine = voice_refine(State(state.clone()), Bytes::new())
        .await
        .into_response();
    assert_eq!(refine.status(), StatusCode::FORBIDDEN);
    let denied = voice_stream(State(state.clone())).await.into_response();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let body = axum::body::to_bytes(denied.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["code"],
        "local_only"
    );

    state.remote = false;
    assert!(
        status(&state).await["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == "smart_dictation")
    );
    let accepted = voice_stream(State(state)).await.into_response();
    assert_eq!(accepted.status(), StatusCode::OK);
    let mut frames = accepted.into_body().into_data_stream();
    let first = tokio::time::timeout(Duration::from_secs(5), frames.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(&first).contains("event: status"));
}

#[cfg(test)]
#[tokio::test]
async fn voice_tts_stop_returns_stopped_true() {
    use std::sync::Arc;

    use axum::http::StatusCode;

    let folder = crate::routes::fixture::TempDir::new("voice-tts-stop");
    let core = Core::open(orbyn_core::CoreConfig::new(
        folder.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let access = Arc::new(crate::Access::new("token", vec![], None));
    let state = AppState::new(Arc::new(core), access, false, None);
    let response = voice_tts_stop(State(state.clone()), Bytes::new())
        .await
        .into_response();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["stopped"], true);
    assert_eq!(payload["muted"], false);

    let muted_res = voice_tts_stop(
        State(state.clone()),
        Bytes::from_static(br#"{"muted":true}"#),
    )
    .await
    .into_response();
    assert_eq!(muted_res.status(), StatusCode::OK);
    let muted_payload: Value = serde_json::from_slice(
        &axum::body::to_bytes(muted_res.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(muted_payload["stopped"], true);
    assert_eq!(muted_payload["muted"], true);
    assert!(state.core.is_voice_tts_muted());

    let unmuted_res = voice_tts_stop(
        State(state.clone()),
        Bytes::from_static(br#"{"muted":false}"#),
    )
    .await
    .into_response();
    assert_eq!(unmuted_res.status(), StatusCode::OK);
    let unmuted_payload: Value = serde_json::from_slice(
        &axum::body::to_bytes(unmuted_res.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(unmuted_payload["stopped"], false);
    assert_eq!(unmuted_payload["muted"], false);
    assert!(!state.core.is_voice_tts_muted());

    // Whitespace-only body and empty JSON object `{}` preserve stop-only semantics without muting.
    for empty_like in [Bytes::from_static(b"   \n\t "), Bytes::from_static(b"{}")] {
        let res = voice_tts_stop(State(state.clone()), empty_like)
            .await
            .into_response();
        assert_eq!(res.status(), StatusCode::OK);
        let p: Value =
            serde_json::from_slice(&axum::body::to_bytes(res.into_body(), 4096).await.unwrap())
                .unwrap();
        assert_eq!(p["stopped"], true);
        assert_eq!(p["muted"], false);
    }

    // Invalid JSON body fails cleanly with 400 Bad Request.
    let bad = voice_tts_stop(State(state), Bytes::from_static(b"{not-json"))
        .await
        .into_response();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
}

#[cfg(test)]
#[tokio::test]
async fn voice_live_status_start_and_stop_routes_enforce_enabled_and_local_hybrid_default() {
    use std::sync::Arc;

    use axum::http::StatusCode;
    use orbyn_contracts::{LiveTalkerProvider, VoiceConfig};

    let folder = crate::routes::fixture::TempDir::new("voice-live-routes");
    let core = Arc::new(
        Core::open(orbyn_core::CoreConfig::new(
            folder.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap(),
    );
    let access = Arc::new(crate::Access::new("token", vec![], None));
    let state = AppState::new(Arc::clone(&core), access, false, None);

    let missing = || {
        Query(ChiefModelQuery {
            thread_id: "missing".into(),
        })
    };
    let mut remote = state.clone();
    remote.remote = true;
    let denied = chief_model(State(remote), missing()).await.into_response();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let unavailable = chief_model(State(state.clone()), missing())
        .await
        .into_response();
    assert_eq!(unavailable.status(), StatusCode::BAD_REQUEST);

    // Status works while inactive and defaults to local_hybrid without Computer Use tools.
    let status_res = voice_live_status(State(state.clone()))
        .await
        .into_response();
    assert_eq!(status_res.status(), StatusCode::OK);
    let status_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(status_res.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status_json["active"], false);
    assert_eq!(status_json["provider"], "local_hybrid");
    assert_eq!(status_json["key_configured"], true);

    // Start fails with 400 when Streaming Voice is disabled.
    let disabled_start = voice_live_start(State(state.clone()), Bytes::new())
        .await
        .into_response();
    assert_eq!(disabled_start.status(), StatusCode::BAD_REQUEST);

    // Enable Streaming Voice, start local_hybrid live talker, then stop cleanly.
    core.set_voice_config(VoiceConfig {
        enabled: true,
        live_provider: LiveTalkerProvider::LocalHybrid,
        ..VoiceConfig::default()
    })
    .unwrap();

    let started = voice_live_start(
        State(state.clone()),
        Bytes::from_static(br#"{"external_audio":true}"#),
    )
    .await
    .into_response();
    assert_eq!(started.status(), StatusCode::OK);
    let started_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(started.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(started_json["active"], true);
    assert_eq!(started_json["provider"], "local_hybrid");
    assert_eq!(started_json["screen_frames_enabled"], false);

    let legacy_chief = voice_live_start(
        State(state.clone()),
        Bytes::from_static(br#"{"call_id":"voice-0123456789abcdef0123456789abcdef","expected_routing_mode":"chief_chat","external_audio":true}"#),
    ).await.into_response();
    assert_eq!(legacy_chief.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        core.live_talker_status().unwrap().session_id.as_deref(),
        started_json["session_id"].as_str()
    );

    let missing = voice_live_stop_session(State(state.clone()), Json(serde_json::json!({})))
        .await
        .into_response();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let stale = voice_live_stop_session(
        State(state.clone()),
        Json(serde_json::json!({"expected_session_id": "old"})),
    )
    .await
    .into_response();
    assert_eq!(stale.status(), StatusCode::OK);
    assert!(core.live_talker_status().unwrap().active);
    let stopped = voice_live_stop_session(
        State(state),
        Json(serde_json::json!({"expected_session_id": started_json["session_id"]})),
    )
    .await
    .into_response();
    assert_eq!(stopped.status(), StatusCode::OK);
    let stopped_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(stopped.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(stopped_json["stopped"], true);
}

#[cfg(test)]
#[tokio::test]
async fn voice_catalog_and_preview_routes_return_presets_and_clamp_rate() {
    use std::sync::Arc;

    use axum::http::StatusCode;

    let folder = crate::routes::fixture::TempDir::new("voice-preview-routes");
    let core = Arc::new(
        Core::open(orbyn_core::CoreConfig::new(
            folder.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap(),
    );
    let access = Arc::new(crate::Access::new("token", vec![], None));
    let state = AppState::new(Arc::clone(&core), access, false, None);

    let catalog_res = voice_catalog(State(state.clone())).await.into_response();
    assert_eq!(catalog_res.status(), StatusCode::OK);
    let catalog_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(catalog_res.into_body(), 16384)
            .await
            .unwrap(),
    )
    .unwrap();
    let voices = catalog_json["voices"].as_array().expect("voices array");
    assert_eq!(voices.len(), 6);
    assert!(
        voices
            .iter()
            .any(|v| v["id"] == "sage" && v["name"] == "Sage")
    );
    assert!(
        voices
            .iter()
            .any(|v| v["id"] == "helix" && v["name"] == "Helix")
    );
    assert_eq!(catalog_json["default_voice"], "sage");
    assert!((catalog_json["default_speed"].as_f64().unwrap() - 1.0).abs() < 1e-5);
    assert!(
        catalog_json["languages"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|l| l == "auto") && arr.iter().any(|l| l == "en"))
    );
    assert_eq!(catalog_json["vad_backend"], "adaptive_spectral");
    assert_eq!(catalog_json["min_turn_end_silence_ms"], 400);
    assert_eq!(catalog_json["max_turn_end_silence_ms"], 900);

    // Phase 4B request fields (`voice_id`, `language`, `speed`) map preset & clamp speed.
    let preview_res = voice_preview(
        State(state.clone()),
        Bytes::from_static(br#"{"voice_id":"sage","language":"en","speed":2.5}"#),
    )
    .await
    .into_response();
    assert_eq!(preview_res.status(), StatusCode::OK);
    let preview_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(preview_res.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(preview_json["voice_id"], "sage");
    assert_eq!(preview_json["voice_name"], "Samantha");
    assert_eq!(preview_json["locale"], "en-US");
    assert!((preview_json["tts_rate"].as_f64().unwrap() - 1.5).abs() < 1e-5);
    assert_eq!(preview_json["ok"], preview_json["spoken"]);
    assert_eq!(preview_json["spoken"], preview_json["played"]);
    assert!(!preview_json["sample_text"].as_str().unwrap().is_empty());

    // Canonical fields map another preset and clamp low speeds to the minimum rate.
    let clamp_res = voice_preview(
        State(state.clone()),
        Bytes::from_static(br#"{"voice_id":"helix","language":"en-GB","speed":0.4}"#),
    )
    .await
    .into_response();
    assert_eq!(clamp_res.status(), StatusCode::OK);
    let clamp_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(clamp_res.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(clamp_json["voice_id"], "helix");
    assert_eq!(clamp_json["voice_name"], "Daniel");
    assert_eq!(clamp_json["locale"], "en-GB");
    assert!((clamp_json["tts_rate"].as_f64().unwrap() - 0.75).abs() < 1e-5);

    // Malformed JSON fails cleanly with 400 Bad Request.
    let bad = voice_preview(State(state), Bytes::from_static(b"{not-json"))
        .await
        .into_response();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
}
