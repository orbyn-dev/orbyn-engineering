//! Streaming Voice runtime endpoints: SSE transcript/status stream and start/stop controls.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::{Stream, StreamExt, stream};
use orbyn_core::CoreError;
use orbyn_core::plugins::voice::VoiceStartRequest;
use tokio::sync::broadcast::error::RecvError;

use crate::http::{ApiResult, AppState};

const VOICE_KEEP_ALIVE: Duration = Duration::from_secs(15);

pub(super) async fn voice_stream(
    State(state): State<AppState>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Subscribe before taking the status snapshot so no transition is missed.
    let rx = state.core.voice.subscribe();
    let snapshot = state.core.voice_status()?;
    let initial = Event::default()
        .event("status")
        .json_data(&snapshot)
        .ok()
        .map(Ok);

    let live = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Ok(frame) = Event::default().event("transcript").json_data(&event) {
                        return Some((Ok(frame), rx));
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });

    let combined = stream::iter(initial).chain(live);
    Ok(Sse::new(combined).keep_alive(KeepAlive::new().interval(VOICE_KEEP_ALIVE)))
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

pub(super) async fn voice_stop(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.core.stop_voice())
}
