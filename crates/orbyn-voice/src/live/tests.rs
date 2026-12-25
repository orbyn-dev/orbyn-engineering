use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::json;
use tokio::sync::mpsc;

use crate::audio::FakeAudioSource;
use crate::error::{VoiceError, VoiceResult};
use crate::live::gemini::{self, GeminiLiveBackend};
use crate::live::local_hybrid::LocalHybridBackend;
use crate::live::openai::{self, OpenAiRealtimeBackend};
use crate::live::{
    FakeLiveTalkerBackend, LiveFrameSession, LiveFrameTransport, LiveTalkerBackend,
    LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider, LiveToolSpec, SecretApiKey,
    is_stop_phrase, redact_secret,
};
use crate::tts::FakeTtsEngine;

struct MockSession {
    outbound: Arc<Mutex<Vec<String>>>,
    closed: Arc<Mutex<bool>>,
}

#[async_trait]
impl LiveFrameSession for MockSession {
    async fn send_text_frame(&self, payload: String) -> VoiceResult<()> {
        self.outbound.lock().expect("outbound").push(payload);
        Ok(())
    }

    async fn close(&self) -> VoiceResult<()> {
        *self.closed.lock().expect("closed") = true;
        Ok(())
    }
}

pub(super) struct MockTransport {
    pub(super) captured_url: Arc<Mutex<Option<String>>>,
    captured_headers: Arc<Mutex<Vec<(String, String)>>>,
    outbound: Arc<Mutex<Vec<String>>>,
    inbound_tx: Arc<Mutex<Option<mpsc::UnboundedSender<String>>>>,
    closed: Arc<Mutex<bool>>,
    fail_with: Option<String>,
}

impl MockTransport {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            captured_url: Arc::new(Mutex::new(None)),
            captured_headers: Arc::new(Mutex::new(Vec::new())),
            outbound: Arc::new(Mutex::new(Vec::new())),
            inbound_tx: Arc::new(Mutex::new(None)),
            closed: Arc::new(Mutex::new(false)),
            fail_with: None,
        })
    }

    fn failing(message: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            captured_url: Arc::new(Mutex::new(None)),
            captured_headers: Arc::new(Mutex::new(Vec::new())),
            outbound: Arc::new(Mutex::new(Vec::new())),
            inbound_tx: Arc::new(Mutex::new(None)),
            closed: Arc::new(Mutex::new(false)),
            fail_with: Some(message.into()),
        })
    }

    pub(super) fn push_server_frame(&self, frame: serde_json::Value) {
        if let Some(tx) = self.inbound_tx.lock().expect("inbound_tx").as_ref() {
            let _ = tx.send(frame.to_string());
        }
    }

    pub(super) fn outbound_json(&self) -> Vec<serde_json::Value> {
        self.outbound
            .lock()
            .expect("outbound")
            .iter()
            .map(|raw| serde_json::from_str(raw).expect("valid json"))
            .collect()
    }
}

#[async_trait]
impl LiveFrameTransport for MockTransport {
    async fn connect(
        &self,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> VoiceResult<(Box<dyn LiveFrameSession>, mpsc::UnboundedReceiver<String>)> {
        *self.captured_url.lock().expect("url") = Some(url.to_owned());
        *self.captured_headers.lock().expect("headers") = headers;
        if let Some(ref message) = self.fail_with {
            return Err(VoiceError::RuntimeUnavailable {
                engine: "mock_ws".to_owned(),
                detail: message.clone(),
            });
        }
        let (tx, rx) = mpsc::unbounded_channel();
        *self.inbound_tx.lock().expect("inbound_tx") = Some(tx);
        Ok((
            Box::new(MockSession {
                outbound: Arc::clone(&self.outbound),
                closed: Arc::clone(&self.closed),
            }),
            rx,
        ))
    }
}

fn samples_to_pcm16_le(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        let clamped = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&clamped.to_le_bytes());
    }
    out
}

fn sample_tools() -> Vec<LiveToolSpec> {
    vec![LiveToolSpec {
        name: "delegate_task".to_owned(),
        description: "Delegate work to Chief of Staff.".to_owned(),
        parameters: json!({
            "type": "object",
            "properties": { "prompt": { "type": "string" } },
            "required": ["prompt"]
        }),
        non_blocking: true,
    }]
}

#[test]
fn stop_phrase_matches_canonical_interrupt_commands() {
    for phrase in [
        "stop",
        "STOP!",
        "Stop everything.",
        "cancel",
        "Hold on!",
        "  hold   on  ",
        "cancel that",
        "stop talking",
    ] {
        assert!(is_stop_phrase(phrase), "expected stop phrase: {phrase}");
    }
    for non_stop in ["stop by the store", "don't stop now", "run cargo test", ""] {
        assert!(
            !is_stop_phrase(non_stop),
            "did not expect stop phrase: {non_stop}"
        );
    }
}

#[test]
fn secret_api_key_redacts_in_debug_and_error_scrubbing() {
    let raw = "sk-live-secret-key-987654321";
    let key = SecretApiKey::new(raw).expect("valid key");
    let debug = format!("{key:?}");
    assert!(!debug.contains(raw));
    assert!(debug.contains("REDACTED"));

    let scrubbed = redact_secret(&format!("upstream rejected token {raw} at handshake"), &key);
    assert!(!scrubbed.contains(raw));
    assert!(scrubbed.contains("[REDACTED]"));
}

#[tokio::test]
async fn local_hybrid_speaks_barges_in_and_cuts_off_on_stop_phrase() {
    let tts = Arc::new(FakeTtsEngine::new());
    let mut backend = LocalHybridBackend::new(tts.clone());
    let mut rx = backend
        .connect(LiveTalkerConfig::default())
        .await
        .expect("connect");

    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Listening);

    // Screen frames strictly rejected when disabled.
    assert!(backend.send_screen_frame_jpeg(&[0xFF, 0xD8]).await.is_err());

    // Speak assistant text via TTS.
    backend
        .send_text("Checks passed on PR 4554.")
        .await
        .expect("speak");
    assert!(backend.is_assistant_speaking());
    assert_eq!(tts.spoken_texts(), vec!["Checks passed on PR 4554."]);
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "Checks passed on PR 4554.".to_owned(),
            is_final: true,
        }
    );

    // Strong user speech PCM16 triggers automatic barge-in and stops TTS.
    let loud_speech = samples_to_pcm16_le(&FakeAudioSource::sine_wave_ms(500.0, 0.45, 160));
    backend
        .send_audio_pcm16(&loud_speech, 16_000)
        .await
        .expect("send audio");
    assert!(!backend.is_assistant_speaking());
    assert_eq!(tts.stop_count(), 1);
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::BargedIn);

    // Speaking again, then ASR final "stop everything!" emits BargedIn + UserTranscript + StoppedByVoice.
    backend
        .send_text("Starting build now.")
        .await
        .expect("speak 2");
    let _ = rx.recv().await.unwrap();
    backend
        .ingest_asr_transcript("Stop everything!", true)
        .expect("ingest stop");

    let mut events = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        events.push(ev);
    }
    assert!(events.contains(&LiveTalkerEvent::BargedIn));
    assert!(events.contains(&LiveTalkerEvent::UserTranscript {
        text: "Stop everything!".to_owned(),
        is_final: true,
    }));
    assert!(events.contains(&LiveTalkerEvent::StoppedByVoice));
    assert!(tts.stop_count() >= 2);

    // Assistant speaking automatically clears once playback window elapses and non-speaking
    // chunks adapt the background noise floor.
    backend.send_text("Short reply.").await.expect("speak 3");
    let _ = rx.recv().await.unwrap();
    assert!(backend.is_assistant_speaking());
    backend.expire_speaking_for_test();
    assert!(!backend.is_assistant_speaking());
    let floor_before = backend.noise_floor_rms();
    let hiss = samples_to_pcm16_le(&FakeAudioSource::sine_wave_ms(6500.0, 0.25, 160));
    for _ in 0..4 {
        backend
            .send_audio_pcm16(&hiss, 16_000)
            .await
            .expect("adapt floor");
    }
    assert!(backend.noise_floor_rms() > floor_before);

    backend.close().await.expect("close");
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Closed);
}

#[tokio::test]
async fn gemini_live_framing_headers_events_and_zero_leak_redaction() {
    let raw_key = "AIzaSy-secret-gemini-live-test-key";
    let key = SecretApiKey::new(raw_key).expect("key");
    let transport = MockTransport::new();
    let mut backend = GeminiLiveBackend::with_transport(
        key.clone(),
        Some("ws://127.0.0.1:9999/bidi"),
        Some("gemini-2.0-flash-live-001"),
        transport.clone(),
    );

    // Debug output and URL must NEVER contain the API key.
    assert!(!format!("{backend:?}").contains(raw_key));
    assert!(!backend.endpoint_url().contains(raw_key));

    let cfg = LiveTalkerConfig {
        provider: LiveTalkerProvider::GeminiLive,
        voice_name: Some("Puck".to_owned()),
        tools: sample_tools(),
        enable_screen_frames: false,
        ..LiveTalkerConfig::default()
    };
    let mut rx = backend.connect(cfg).await.expect("connect");

    // Auth header uses x-goog-api-key.
    let headers = transport.captured_headers.lock().expect("headers").clone();
    assert_eq!(
        headers,
        vec![("x-goog-api-key".to_owned(), raw_key.to_owned())]
    );

    // Screen frames rejected when enable_screen_frames is false.
    assert!(backend.send_screen_frame_jpeg(b"jpeg-bytes").await.is_err());

    // Send PCM16, text, and tool result frames.
    backend
        .send_audio_pcm16(&[1, 2, 3, 4], 16_000)
        .await
        .expect("audio");
    backend.send_text("PR checks passed").await.expect("text");
    backend
        .send_tool_result("call_1", "delegate_task", json!({ "run_id": "run_42" }))
        .await
        .expect("tool result");

    let outbound = transport.outbound_json();
    assert_eq!(outbound.len(), 4);
    assert_eq!(
        outbound[0]["setup"]["model"],
        "models/gemini-2.0-flash-live-001"
    );
    assert_eq!(
        outbound[0]["setup"]["tools"][0]["functionDeclarations"][0]["name"],
        "delegate_task"
    );
    assert_eq!(
        outbound[1]["realtimeInput"]["mediaChunks"][0]["mimeType"],
        "audio/pcm;rate=16000"
    );
    assert_eq!(
        outbound[2]["clientContent"]["turns"][0]["parts"][0]["text"],
        "PR checks passed"
    );
    assert_eq!(
        outbound[3]["toolResponse"]["functionResponses"][0]["id"],
        "call_1"
    );

    // Parse server frames: setupComplete, audio + text, interrupted, toolCall.
    transport.push_server_frame(json!({ "setupComplete": {} }));
    transport.push_server_frame(json!({
        "serverContent": {
            "turnComplete": true,
            "modelTurn": {
                "parts": [
                    { "text": "On it." },
                    { "inlineData": { "mimeType": "audio/pcm;rate=24000", "data": BASE64_STANDARD.encode([9u8, 8, 7]) } }
                ]
            }
        }
    }));
    transport.push_server_frame(json!({
        "toolCall": {
            "functionCalls": [{
                "id": "call_99",
                "name": "task_status",
                "args": { "thread_id": "thr_1" }
            }]
        }
    }));

    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Listening);
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "On it.".to_owned(),
            is_final: true,
        }
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantAudioPcm24k(vec![9, 8, 7])
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::ToolCall {
            call_id: "call_99".to_owned(),
            name: "task_status".to_owned(),
            arguments: json!({ "thread_id": "thr_1" }),
        }
    );

    // JPEG encoder sanity check.
    let jpeg_frame = gemini::encode_screen_frame_jpeg(&[0xFF, 0xD8, 0xFF]);
    assert_eq!(
        jpeg_frame["realtimeInput"]["mediaChunks"][0]["mimeType"],
        "image/jpeg"
    );

    // Upstream server error echoing API key MUST be scrubbed before broadcast.
    transport.push_server_frame(json!({
        "error": { "message": format!("API key {raw_key} was rejected") }
    }));
    match rx.recv().await.unwrap() {
        LiveTalkerEvent::Error { message } => {
            assert!(!message.contains(raw_key));
            assert!(message.contains("[REDACTED]"));
        }
        other => panic!("expected redacted Error event, got {other:?}"),
    }

    // Close emits exactly one Closed event (no duplicates).
    backend.close().await.expect("close");
    backend.close().await.expect("second close");
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Closed);
    assert!(rx.try_recv().is_err());

    // Non-loopback ws:// and ?key= query strings are rejected.
    assert!(gemini::build_endpoint_url(Some("ws://example.com/bidi")).is_err());
    assert!(gemini::build_endpoint_url(Some("wss://example.com/bidi?key=secret")).is_err());
    assert!(gemini::build_endpoint_url(Some("ws://127.0.0.1:9999/bidi")).is_ok());

    // Transport error containing the raw key is scrubbed before returning.
    let failing = MockTransport::failing(format!("handshake failed with key={raw_key}"));
    let mut bad_backend = GeminiLiveBackend::with_transport(key, None, None, failing);
    let err = bad_backend
        .connect(LiveTalkerConfig::default())
        .await
        .expect_err("must fail");
    assert!(!err.to_string().contains(raw_key));
    assert!(err.to_string().contains("[REDACTED]"));
}

#[tokio::test]
async fn openai_realtime_framing_headers_events_and_zero_leak_redaction() {
    let raw_key = "sk-proj-openai-realtime-secret-test";
    let key = SecretApiKey::new(raw_key).expect("key");
    let transport = MockTransport::new();
    let mut backend = OpenAiRealtimeBackend::with_transport(
        key.clone(),
        Some("ws://127.0.0.1:9998/v1/realtime"),
        Some("gpt-4o-realtime-preview"),
        transport.clone(),
    );

    assert!(!format!("{backend:?}").contains(raw_key));
    assert!(!backend.endpoint_url().contains(raw_key));
    assert!(
        backend
            .endpoint_url()
            .contains("model=gpt-4o-realtime-preview")
    );

    let cfg = LiveTalkerConfig {
        provider: LiveTalkerProvider::OpenAiRealtime,
        voice_name: Some("verse".to_owned()),
        tools: sample_tools(),
        enable_screen_frames: false,
        ..LiveTalkerConfig::default()
    };
    let mut rx = backend.connect(cfg).await.expect("connect");

    let headers = transport.captured_headers.lock().expect("headers").clone();
    assert_eq!(
        headers,
        vec![("Authorization".to_owned(), format!("Bearer {raw_key}"))]
    );
    assert!(
        !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("OpenAI-Beta"))
    );

    // Screen frames strictly rejected when disabled.
    assert!(backend.send_screen_frame_jpeg(b"jpeg").await.is_err());

    backend
        .send_audio_pcm16(&[5, 6], 24_000)
        .await
        .expect("audio");
    backend.interrupt_playback().await.expect("barge-in cancel");
    backend
        .send_tool_result("call_7", "delegate_task", json!({ "ok": true }))
        .await
        .expect("tool result");

    let outbound = transport.outbound_json();
    assert_eq!(outbound[0]["type"], "session.update");
    assert_eq!(outbound[0]["session"]["type"], "realtime");
    assert_eq!(
        outbound[0]["session"]["output_modalities"],
        json!(["audio"])
    );
    assert_eq!(outbound[0]["session"]["audio"]["output"]["voice"], "verse");
    assert_eq!(outbound[0]["session"]["tools"][0]["name"], "delegate_task");
    assert_eq!(outbound[1]["type"], "input_audio_buffer.append");
    assert_eq!(outbound[2]["type"], "response.cancel");
    assert_eq!(outbound[3]["type"], "conversation.item.create");
    assert_eq!(outbound[3]["item"]["type"], "function_call_output");
    assert_eq!(outbound[3]["item"]["call_id"], "call_7");
    assert_eq!(outbound[4]["type"], "response.create");

    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::BargedIn);

    // Server events: session.updated, transcription stop phrase, audio delta, tool call.
    transport.push_server_frame(json!({ "type": "session.updated" }));
    transport.push_server_frame(json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "transcript": "hold on"
    }));
    transport.push_server_frame(json!({
        "type": "response.audio.delta",
        "delta": BASE64_STANDARD.encode([1u8, 2, 3, 4])
    }));
    transport.push_server_frame(json!({
        "type": "response.function_call_arguments.done",
        "call_id": "call_88",
        "name": "stop_task",
        "arguments": "{\"thread_id\":\"t1\"}"
    }));

    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Listening);
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::UserTranscript {
            text: "hold on".to_owned(),
            is_final: true,
        }
    );
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::StoppedByVoice);
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantAudioPcm24k(vec![1, 2, 3, 4])
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::ToolCall {
            call_id: "call_88".to_owned(),
            name: "stop_task".to_owned(),
            arguments: json!({ "thread_id": "t1" }),
        }
    );

    // JPEG encoder sanity check.
    let img = openai::encode_screen_frame_item(&[0xFF, 0xD8]);
    assert_eq!(img["item"]["content"][0]["type"], "input_image");

    // Upstream server error echoing API key MUST be scrubbed before broadcast.
    transport.push_server_frame(json!({
        "type": "error",
        "error": { "message": format!("Invalid Bearer {raw_key}") }
    }));
    match rx.recv().await.unwrap() {
        LiveTalkerEvent::Error { message } => {
            assert!(!message.contains(raw_key));
            assert!(message.contains("[REDACTED]"));
        }
        other => panic!("expected redacted Error event, got {other:?}"),
    }

    // Close emits exactly one Closed event (no duplicates).
    backend.close().await.expect("close");
    backend.close().await.expect("second close");
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Closed);
    assert!(rx.try_recv().is_err());

    // Non-loopback ws:// and ?key= query strings are rejected.
    assert!(openai::build_endpoint_url(Some("ws://api.openai.com/v1/realtime"), None).is_err());
    assert!(
        openai::build_endpoint_url(Some("wss://api.openai.com/v1/realtime?key=secret"), None)
            .is_err()
    );
    assert!(openai::build_endpoint_url(Some("ws://localhost:8080/v1/realtime"), None).is_ok());

    // Failing transport redacts key.
    let failing = MockTransport::failing(format!("401 invalid Bearer {raw_key}"));
    let mut bad_backend = OpenAiRealtimeBackend::with_transport(key, None, None, failing);
    let err = bad_backend
        .connect(LiveTalkerConfig::default())
        .await
        .expect_err("must fail");
    assert!(!err.to_string().contains(raw_key));
    assert!(err.to_string().contains("[REDACTED]"));
}

#[tokio::test]
async fn fake_live_talker_records_calls_and_enforces_screen_frame_gate() {
    let (mut backend, handle) = FakeLiveTalkerBackend::new(LiveTalkerProvider::LocalHybrid);
    let mut rx = backend
        .connect(LiveTalkerConfig::default())
        .await
        .expect("connect");

    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Listening);
    assert!(backend.send_screen_frame_jpeg(&[1, 2, 3]).await.is_err());

    backend.send_text("hello").await.expect("send text");
    backend.interrupt_playback().await.expect("interrupt");
    backend
        .send_tool_result("c1", "task_status", json!({ "active": 0 }))
        .await
        .expect("tool result");
    backend.close().await.expect("close");

    assert_eq!(handle.sent_texts(), vec!["hello"]);
    assert_eq!(handle.interrupt_count(), 1);
    assert_eq!(handle.tool_results().len(), 1);
    assert!(handle.is_closed());
}
