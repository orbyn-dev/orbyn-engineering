//! Live Talker SSE event stream, mute, interrupt/barge-in, and external audio/transcript routes.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::{Stream, StreamExt, stream};
use orbyn_core::plugins::voice::{
    LiveTalkerAudioRequest, LiveTalkerEvent, LiveTalkerMuteRequest, LiveTalkerTranscriptRequest,
};
use orbyn_core::{Core, CoreError};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::http::{ApiFailure, ApiResult, AppState};

const VOICE_LIVE_KEEP_ALIVE: Duration = Duration::from_secs(15);

fn parse_body<T: DeserializeOwned>(body: &Bytes, label: &str) -> Result<T, CoreError> {
    serde_json::from_slice(body)
        .map_err(|err| CoreError::Invalid(format!("Invalid live talker {label} request: {err}")))
}

fn map_live_event(event: LiveTalkerEvent) -> Option<(&'static str, Value)> {
    match event {
        event @ LiveTalkerEvent::ChiefHandoff(_) => Some(("chief_handoff", json!(event))),
        LiveTalkerEvent::Speaking => Some(("speaking", json!({ "type": "speaking" }))),
        LiveTalkerEvent::Listening => Some(("listening", json!({ "type": "listening" }))),
        LiveTalkerEvent::UserTranscript { text, is_final } => Some((
            "user_transcript",
            json!({ "type": "user_transcript", "text": text, "is_final": is_final }),
        )),
        LiveTalkerEvent::AssistantText { text, is_final } => Some((
            "assistant_text",
            json!({ "type": "assistant_text", "text": text, "is_final": is_final }),
        )),
        LiveTalkerEvent::TurnNotice { kind, message } => Some((
            "turn_notice",
            json!({ "type": "turn_notice", "kind": kind, "message": message }),
        )),
        LiveTalkerEvent::BargedIn => Some(("barged_in", json!({ "type": "barged_in" }))),
        LiveTalkerEvent::StoppedByVoice => {
            Some(("stopped_by_voice", json!({ "type": "stopped_by_voice" })))
        }
        LiveTalkerEvent::Muted { muted } => {
            Some(("muted", json!({ "type": "muted", "muted": muted })))
        }
        LiveTalkerEvent::Error { message } => {
            Some(("error", json!({ "type": "error", "message": message })))
        }
        LiveTalkerEvent::Closed => Some(("closed", json!({ "type": "closed" }))),
        LiveTalkerEvent::AssistantAudioPcm24k(_) | LiveTalkerEvent::ToolCall { .. } => None,
    }
}

/// Subscribes to [`LiveTalkerEvent`]s before reading status so subscribers never miss transitions.
pub(super) fn voice_live_frames(
    core: &Core,
) -> Result<impl Stream<Item = (&'static str, Value)> + use<>, CoreError> {
    let (rx, handoff) = core.subscribe_live_with_handoff();
    let status = serde_json::to_value(core.live_talker_status()?)?;
    let live = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Some(frame) = map_live_event(event) {
                        return Some((frame, rx));
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Ok(stream::once(async move { ("status", status) })
        .chain(stream::iter(handoff.and_then(map_live_event)))
        .chain(live))
}

pub(super) async fn voice_live_stream(
    State(state): State<AppState>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    if state.remote {
        return Err(ApiFailure::forbidden(
            "local_only",
            "Do this from the computer the app runs on.",
        ));
    }
    let frames = voice_live_frames(&state.core)?.filter_map(|(kind, payload)| async move {
        Event::default().event(kind).json_data(payload).ok().map(Ok)
    });
    Ok(Sse::new(frames).keep_alive(KeepAlive::new().interval(VOICE_LIVE_KEEP_ALIVE)))
}

pub(super) async fn voice_live_mute(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: LiveTalkerMuteRequest = parse_body(&body, "mute")?;
    Ok(Json(state.core.set_live_talker_muted(req.muted)?))
}

pub(super) async fn voice_live_interrupt(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.interrupt_live_talker().await?))
}

pub(super) async fn voice_live_tts_pause(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.pause_live_talker_tts()?))
}

pub(super) async fn voice_live_tts_resume(
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.resume_live_talker_tts()?))
}

pub(super) async fn voice_live_transcript(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: LiveTalkerTranscriptRequest = parse_body(&body, "transcript")?;
    Ok(Json(state.core.ingest_live_transcript(req).await?))
}

pub(super) async fn voice_live_audio(
    State(state): State<AppState>,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    let req: LiveTalkerAudioRequest = parse_body(&body, "audio")?;
    Ok(Json(state.core.ingest_live_audio(req).await?))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    use futures_util::StreamExt;
    use orbyn_contracts::{LiveTalkerProvider, VoiceConfig};
    use orbyn_core::Core;
    use orbyn_core::plugins::voice::{
        LiveTalkerEvent, LiveTalkerStartRequest, VoiceTurnNoticeKind,
    };
    use orbyn_voice::live::{FakeLiveTalkerBackend, LiveTalkerProvider as VoiceLiveProvider};
    use serde_json::Value;

    use crate::http::AppState;

    use super::*;

    async fn json_of(resp: axum::response::Response) -> (StatusCode, Value) {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 16384).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn transcript_retries_cannot_double_deliver_or_cross_sessions() {
        let folder = crate::routes::fixture::TempDir::new("voice-final-retry");
        let cfg =
            orbyn_core::CoreConfig::new(folder.path().join("data"), "http://127.0.0.1:1".into());
        let core = Arc::new(Core::open(cfg).unwrap());
        let state = AppState::new(
            core.clone(),
            Arc::new(crate::Access::new("token", vec![], None)),
            false,
            None,
        );
        core.set_voice_config(VoiceConfig {
            enabled: true,
            live_provider: LiveTalkerProvider::OpenAiRealtime,
            ..Default::default()
        })
        .unwrap();
        let start = || {
            let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::OpenAiRealtime);
            (
                core.start_live_talker_with_backend(
                    LiveTalkerStartRequest::default(),
                    Box::new(backend),
                ),
                handle,
            )
        };
        let (initial, _handle) = start();
        let session = initial.await.unwrap().session_id.unwrap();
        let post = |key: &str, text: &str| {
            let body =
                json!({"text": text, "is_final": true, "session_id": session, "request_id": key})
                    .to_string();
            voice_live_transcript(State(state.clone()), Bytes::from(body))
        };
        let mut events = core.subscribe_live_talker();
        let (first, second) = tokio::join!(post("one", "Check login"), post("one", "Check login"));
        let (_, a) = json_of(first.into_response()).await;
        let (_, b) = json_of(second.into_response()).await;
        assert_ne!(a["accepted"], b["accepted"]);
        assert!(
            !post("one", "Deploy")
                .await
                .into_response()
                .status()
                .is_success()
        );
        let (_, c) = json_of(post("two", "Check login").await.into_response()).await;
        assert_eq!(c["accepted"], true);
        let mut finals = 0;
        while let Ok(event) = events.try_recv() {
            if matches!(
                event,
                LiveTalkerEvent::UserTranscript { is_final: true, .. }
            ) {
                finals += 1;
            }
        }
        assert_eq!(finals, 2);
        core.stop_live_talker().await;
        let (next, _next_handle) = start();
        assert_ne!(
            next.await.unwrap().session_id.as_deref(),
            Some(session.as_str())
        );
        assert_eq!(
            post("three", "Check login").await.into_response().status(),
            StatusCode::BAD_REQUEST
        );
        core.stop_live_talker().await;
    }

    #[tokio::test]
    async fn voice_live_stream_controls_and_ingress_round_trip() {
        let folder = crate::routes::fixture::TempDir::new("voice-live-stream");
        let cfg =
            orbyn_core::CoreConfig::new(folder.path().join("data"), "http://127.0.0.1:1".into());
        let core = Arc::new(Core::open(cfg).unwrap());
        let mut state = AppState::new(
            Arc::clone(&core),
            Arc::new(crate::Access::new("token", vec![], None)),
            true,
            None,
        );

        let (st, j) = json_of(
            voice_live_stream(State(state.clone()))
                .await
                .into_response(),
        )
        .await;
        assert_eq!(
            (st, &j["code"]),
            (StatusCode::FORBIDDEN, &json!("local_only"))
        );
        state.remote = false;

        // Inactive session rejects mute, interrupt, transcript, and audio with 400.
        assert_eq!(
            voice_live_mute(
                State(state.clone()),
                Bytes::from_static(br#"{"muted":true}"#)
            )
            .await
            .into_response()
            .status(),
            StatusCode::BAD_REQUEST
        );
        for resp in [
            voice_live_interrupt(State(state.clone()))
                .await
                .into_response(),
            voice_live_tts_pause(State(state.clone()))
                .await
                .into_response(),
            voice_live_tts_resume(State(state.clone()))
                .await
                .into_response(),
        ] {
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        }
        assert_eq!(
            voice_live_transcript(
                State(state.clone()),
                Bytes::from_static(br#"{"text":"hi","is_final":true}"#),
            )
            .await
            .into_response()
            .status(),
            StatusCode::BAD_REQUEST
        );
        let idle_audio =
            json!({ "pcm16_base64": B64.encode([0u8, 0, 1, 0]), "sample_rate_hz": 16000 })
                .to_string();
        assert_eq!(
            voice_live_audio(State(state.clone()), Bytes::from(idle_audio))
                .await
                .into_response()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let huge_tr = json!({ "text": "x".repeat(16 * 1024 + 1), "is_final": true }).to_string();
        assert_eq!(
            voice_live_transcript(State(state.clone()), Bytes::from(huge_tr))
                .await
                .into_response()
                .status(),
            StatusCode::BAD_REQUEST
        );

        core.set_voice_config(VoiceConfig {
            enabled: true,
            live_provider: LiveTalkerProvider::OpenAiRealtime,
            ..VoiceConfig::default()
        })
        .unwrap();

        let accepted = voice_live_stream(State(state.clone()))
            .await
            .into_response();
        assert_eq!(accepted.status(), StatusCode::OK);
        let mut frames = accepted.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(3), frames.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&first).contains("event: status"));

        let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::OpenAiRealtime);
        core.start_live_talker_with_backend(LiveTalkerStartRequest::default(), Box::new(backend))
            .await
            .unwrap();

        // External audio decodes PCM16 LE and validates base64.
        let pcm = vec![0x10u8, 0x00, 0x20, 0x00];
        let audio =
            json!({ "pcm16_base64": B64.encode(&pcm), "sample_rate_hz": 16000 }).to_string();
        let (st, j) = json_of(
            voice_live_audio(State(state.clone()), Bytes::from(audio))
                .await
                .into_response(),
        )
        .await;
        assert_eq!(
            (st, j),
            (
                StatusCode::OK,
                json!({ "ok": true, "accepted": true, "muted": false })
            )
        );
        assert_eq!(handle.audio_chunks(), vec![(pcm, 16000)]);
        assert_eq!(
            voice_live_audio(
                State(state.clone()),
                Bytes::from_static(br#"{"pcm16_base64":"!!!","sample_rate_hz":16000}"#),
            )
            .await
            .into_response()
            .status(),
            StatusCode::BAD_REQUEST
        );

        // Emit PCM (must skip), captions, mute (suppressing transcript), interrupt, error, closed.
        handle.emit(LiveTalkerEvent::AssistantAudioPcm24k(vec![1, 2, 3, 4]));
        handle.emit(LiveTalkerEvent::UserTranscript {
            text: "Check status".into(),
            is_final: true,
        });
        handle.emit(LiveTalkerEvent::AssistantText {
            text: "All checks green.".into(),
            is_final: true,
        });
        handle.emit(LiveTalkerEvent::Speaking);
        handle.emit(LiveTalkerEvent::TurnNotice {
            kind: VoiceTurnNoticeKind::Steered,
            message: "Added to the active turn.".into(),
        });
        let (st, j) = json_of(
            voice_live_mute(
                State(state.clone()),
                Bytes::from_static(br#"{"muted":true}"#),
            )
            .await
            .into_response(),
        )
        .await;
        assert_eq!(
            (st, j),
            (StatusCode::OK, json!({ "ok": true, "muted": true }))
        );
        assert!(core.live_talker_status().unwrap().muted);
        let (st, j) = json_of(
            voice_live_transcript(
                State(state.clone()),
                Bytes::from_static(br#"{"text":"ignored","is_final":true}"#),
            )
            .await
            .into_response(),
        )
        .await;
        assert_eq!(
            (st, j),
            (
                StatusCode::OK,
                json!({ "ok": true, "accepted": false, "muted": true })
            )
        );
        assert_eq!(
            json_of(
                voice_live_tts_pause(State(state.clone()))
                    .await
                    .into_response()
            )
            .await,
            (StatusCode::OK, json!({ "ok": true, "paused": false }))
        );
        assert_eq!(
            json_of(
                voice_live_tts_resume(State(state.clone()))
                    .await
                    .into_response()
            )
            .await,
            (StatusCode::OK, json!({ "ok": true, "resumed": false }))
        );
        let (st, j) = json_of(voice_live_interrupt(State(state)).await.into_response()).await;
        assert_eq!((st, j), (StatusCode::OK, json!({ "ok": true })));
        handle.emit(LiveTalkerEvent::Error {
            message: "Upstream hiccup".into(),
        });
        handle.emit(LiveTalkerEvent::Closed);

        let mut combined = String::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !combined.contains("event: closed") {
                match frames.next().await {
                    Some(Ok(chunk)) => combined.push_str(&String::from_utf8_lossy(&chunk)),
                    _ => break,
                }
            }
        })
        .await
        .expect("SSE stream delivers full live lifecycle");

        for expected in [
            "event: listening",
            "event: speaking",
            "\"type\":\"speaking\"",
            "event: user_transcript",
            "Check status",
            "event: assistant_text",
            "All checks green.",
            "event: turn_notice",
            "\"type\":\"turn_notice\"",
            "\"kind\":\"steered\"",
            "Added to the active turn.",
            "event: muted",
            "event: barged_in",
            "event: error",
            "Upstream hiccup",
            "event: closed",
        ] {
            assert!(
                combined.contains(expected),
                "missing {expected} in {combined}"
            );
        }
        assert!(!combined.contains("assistant_audio_pcm24k"));
    }
}
