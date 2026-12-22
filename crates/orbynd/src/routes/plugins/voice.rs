//! Streaming Voice runtime endpoints: SSE transcript/status stream and start/stop controls.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::{Stream, StreamExt, stream};
use orbyn_core::plugins::voice::{VoiceStartRequest, VoiceStopRequest};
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

pub(super) async fn voice_tts_stop(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    state.core.stop_voice_tts();
    Ok(Json(serde_json::json!({ "stopped": true })))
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
    let response = voice_tts_stop(State(state)).await.into_response();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["stopped"],
        true
    );
}
