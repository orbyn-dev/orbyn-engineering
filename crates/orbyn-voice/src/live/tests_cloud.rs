use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::json;

use crate::live::gemini::{self, GEMINI_LIVE_DEFAULT_MODEL, GeminiLiveBackend};
use crate::live::openai::{self, OPENAI_REALTIME_DEFAULT_MODEL, OpenAiRealtimeBackend};
use crate::live::tests::MockTransport;
use crate::live::{
    LIVE_MODEL_MAX_LEN, LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider,
    LiveToolSpec, LiveTurnDetectionMode, LiveTurnEagerness, SecretApiKey,
};

#[test]
fn openai_ga_headers_and_semantic_vad_session_update_schema() {
    assert_eq!(OPENAI_REALTIME_DEFAULT_MODEL, "gpt-realtime");

    let key = SecretApiKey::new("sk-ga-test-key").expect("key");
    let headers = openai::build_auth_headers(&key);
    assert_eq!(
        headers,
        vec![(
            "Authorization".to_owned(),
            "Bearer sk-ga-test-key".to_owned()
        )]
    );
    assert!(
        !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("OpenAI-Beta"))
    );

    for (eagerness, expected) in [
        (LiveTurnEagerness::Low, "low"),
        (LiveTurnEagerness::Auto, "auto"),
        (LiveTurnEagerness::Medium, "medium"),
        (LiveTurnEagerness::High, "high"),
    ] {
        let cfg = LiveTalkerConfig {
            provider: LiveTalkerProvider::OpenAiRealtime,
            voice_name: Some("verse".to_owned()),
            tts_rate: Some(1.2),
            turn_detection: LiveTurnDetectionMode::SemanticVad,
            turn_eagerness: eagerness,
            turn_end_silence_ms: Some(500),
            ..LiveTalkerConfig::default()
        };
        let frame = openai::encode_session_update(&cfg);
        let session = &frame["session"];
        assert_eq!(frame["type"], "session.update");
        assert_eq!(session["type"], "realtime");
        assert_eq!(session["output_modalities"], json!(["audio"]));
        assert_eq!(
            session["audio"]["input"]["format"],
            json!({ "type": "audio/pcm", "rate": 24_000 })
        );
        assert_eq!(
            session["audio"]["input"]["transcription"]["model"],
            "gpt-4o-mini-transcribe"
        );
        assert_eq!(
            session["audio"]["output"]["format"],
            json!({ "type": "audio/pcm", "rate": 24_000 })
        );
        assert_eq!(session["audio"]["output"]["voice"], "verse");
        assert_eq!(session["audio"]["output"]["speed"], json!(1.2f32));
        let td = &session["audio"]["input"]["turn_detection"];
        assert_eq!(td["type"], "semantic_vad");
        assert_eq!(td["eagerness"], expected);
        assert_eq!(td["create_response"], true);
        assert_eq!(td["interrupt_response"], true);
        assert!(td.get("silence_duration_ms").is_none());
    }

    let default_session = &openai::encode_session_update(&LiveTalkerConfig::default())["session"];
    assert_eq!(
        default_session["audio"]["input"]["turn_detection"],
        json!({
            "type": "semantic_vad",
            "eagerness": "auto",
            "create_response": true,
            "interrupt_response": true,
        })
    );
    assert!(default_session["audio"]["output"].get("speed").is_none());
}

#[test]
fn openai_server_vad_encodes_interrupt_response_and_optional_clamped_silence() {
    let without_silence = LiveTalkerConfig {
        provider: LiveTalkerProvider::OpenAiRealtime,
        turn_detection: LiveTurnDetectionMode::ServerVad,
        turn_end_silence_ms: None,
        ..LiveTalkerConfig::default()
    };
    let td = &openai::encode_session_update(&without_silence)["session"]["audio"]["input"]["turn_detection"];
    assert_eq!(td["type"], "server_vad");
    assert_eq!(td["create_response"], true);
    assert_eq!(td["interrupt_response"], true);
    assert!(td.get("eagerness").is_none());
    assert!(td.get("silence_duration_ms").is_none());

    let with_silence = LiveTalkerConfig {
        turn_end_silence_ms: Some(200),
        ..without_silence
    };
    let td_clamped = &openai::encode_session_update(&with_silence)["session"]["audio"]["input"]["turn_detection"];
    assert_eq!(td_clamped["type"], "server_vad");
    assert_eq!(td_clamped["interrupt_response"], true);
    assert_eq!(td_clamped["silence_duration_ms"], 400);
}

#[test]
fn openai_endpoint_url_parses_query_keys_fragments_and_strict_model_allowlist() {
    assert_eq!(
        openai::build_endpoint_url(None, None).expect("default"),
        "wss://api.openai.com/v1/realtime?model=gpt-realtime"
    );
    assert_eq!(
        openai::build_endpoint_url(
            Some("wss://api.openai.com/v1/realtime?other_model=foo"),
            Some("gpt-realtime-mini"),
        )
        .expect("other_model must not suppress model"),
        "wss://api.openai.com/v1/realtime?other_model=foo&model=gpt-realtime-mini"
    );
    assert_eq!(
        openai::build_endpoint_url(
            Some("wss://api.openai.com/v1/realtime?other_model=foo#frag"),
            Some("gpt-realtime"),
        )
        .expect("query inserted before fragment"),
        "wss://api.openai.com/v1/realtime?other_model=foo&model=gpt-realtime#frag"
    );
    assert_eq!(
        openai::build_endpoint_url(
            Some("wss://api.openai.com/v1/realtime?model=pinned"),
            Some("gpt-realtime"),
        )
        .expect("existing model param preserved"),
        "wss://api.openai.com/v1/realtime?model=pinned"
    );

    let too_long = "a".repeat(LIVE_MODEL_MAX_LEN + 1);
    for bad in [
        "gpt-realtime%26key%3Dleak",
        "gpt-realtime&key=leak",
        "gpt-realtime=1",
        "models/gpt-realtime",
        "gpt-realtime;ls",
        "gpt..realtime",
        "gpt realtime",
        too_long.as_str(),
    ] {
        assert!(
            openai::build_endpoint_url(None, Some(bad)).is_err(),
            "expected invalid OpenAI model `{bad}` to be rejected"
        );
    }
}

#[tokio::test]
async fn openai_model_override_precedence_barge_in_and_async_tool_output() {
    let key = SecretApiKey::new("sk-test-openai-v4").expect("key");

    let transport = MockTransport::new();
    let mut backend = OpenAiRealtimeBackend::with_transport(
        key.clone(),
        Some("ws://127.0.0.1:9911/v1/realtime"),
        Some("gpt-4o-realtime-preview"),
        transport.clone(),
    );
    let cfg_override = LiveTalkerConfig {
        provider: LiveTalkerProvider::OpenAiRealtime,
        model: Some("  gpt-realtime-mini  ".to_owned()),
        turn_detection: LiveTurnDetectionMode::SemanticVad,
        turn_eagerness: LiveTurnEagerness::High,
        ..LiveTalkerConfig::default()
    };
    let mut rx = backend.connect(cfg_override).await.expect("connect");
    assert_eq!(
        transport.captured_url.lock().expect("url").as_deref(),
        Some("ws://127.0.0.1:9911/v1/realtime?model=gpt-realtime-mini")
    );
    assert_eq!(
        backend.endpoint_url(),
        "ws://127.0.0.1:9911/v1/realtime?model=gpt-realtime-mini"
    );

    transport.push_server_frame(json!({ "type": "input_audio_buffer.speech_started" }));
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::BargedIn);

    transport.push_server_frame(json!({
        "type": "response.output_audio_transcript.delta",
        "delta": "Starting "
    }));
    transport.push_server_frame(json!({
        "type": "response.output_audio_transcript.done",
        "transcript": "Starting now."
    }));
    transport.push_server_frame(json!({
        "type": "response.output_audio.delta",
        "delta": BASE64_STANDARD.encode([10u8, 20, 30, 40])
    }));
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "Starting ".to_owned(),
            is_final: false,
        }
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "Starting now.".to_owned(),
            is_final: true,
        }
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantAudioPcm24k(vec![10, 20, 30, 40])
    );

    backend
        .send_tool_result("call_async_1", "delegate_task", json!({ "admitted": true }))
        .await
        .expect("send tool result");
    let outbound = transport.outbound_json();
    assert_eq!(outbound.len(), 3);
    assert_eq!(outbound[0]["session"]["type"], "realtime");
    assert_eq!(
        outbound[0]["session"]["audio"]["input"]["turn_detection"]["type"],
        "semantic_vad"
    );
    assert_eq!(
        outbound[0]["session"]["audio"]["input"]["turn_detection"]["eagerness"],
        "high"
    );
    assert_eq!(outbound[1]["type"], "conversation.item.create");
    assert_eq!(outbound[1]["item"]["type"], "function_call_output");
    assert_eq!(outbound[1]["item"]["call_id"], "call_async_1");
    assert_eq!(outbound[2]["type"], "response.create");
    backend.close().await.expect("close");

    let t_fallback = MockTransport::new();
    let mut b_fallback = OpenAiRealtimeBackend::with_transport(
        key,
        Some("ws://127.0.0.1:9912/v1/realtime"),
        None,
        t_fallback.clone(),
    );
    let _rx2 = b_fallback
        .connect(LiveTalkerConfig {
            provider: LiveTalkerProvider::OpenAiRealtime,
            model: Some("   ".to_owned()),
            ..LiveTalkerConfig::default()
        })
        .await
        .expect("connect default");
    assert_eq!(
        t_fallback.captured_url.lock().expect("url").as_deref(),
        Some("ws://127.0.0.1:9912/v1/realtime?model=gpt-realtime")
    );
    b_fallback.close().await.expect("close");
}

#[test]
fn gemini_setup_encodes_audio_only_modality_versioned_model_and_non_blocking_tools() {
    assert_eq!(
        GEMINI_LIVE_DEFAULT_MODEL,
        "models/gemini-2.5-flash-native-audio-preview-12-2025"
    );

    let cfg = LiveTalkerConfig {
        provider: LiveTalkerProvider::GeminiLive,
        tools: vec![
            LiveToolSpec {
                name: "delegate_task".to_owned(),
                description: "Async delegation".to_owned(),
                parameters: json!({ "type": "object", "properties": {} }),
                non_blocking: true,
            },
            LiveToolSpec {
                name: "task_status".to_owned(),
                description: "Quick status check".to_owned(),
                parameters: json!({ "type": "object", "properties": {} }),
                non_blocking: false,
            },
        ],
        ..LiveTalkerConfig::default()
    };

    let setup = gemini::encode_setup_message(GEMINI_LIVE_DEFAULT_MODEL, &cfg);
    assert_eq!(
        setup["setup"]["model"],
        "models/gemini-2.5-flash-native-audio-preview-12-2025"
    );
    assert_eq!(
        setup["setup"]["generationConfig"]["responseModalities"],
        json!(["AUDIO"])
    );
    assert_eq!(setup["setup"]["inputAudioTranscription"], json!({}));
    assert_eq!(setup["setup"]["outputAudioTranscription"], json!({}));

    let decls = setup["setup"]["tools"][0]["functionDeclarations"]
        .as_array()
        .expect("functionDeclarations array");
    assert_eq!(decls.len(), 2);
    assert_eq!(decls[0]["name"], "delegate_task");
    assert_eq!(decls[0]["behavior"], "NON_BLOCKING");
    assert_eq!(decls[1]["name"], "task_status");
    assert!(decls[1].get("behavior").is_none());

    assert_eq!(
        gemini::encode_setup_message("gemini-2.5-flash-native-audio-preview-12-2025", &cfg)["setup"]
            ["model"],
        "models/gemini-2.5-flash-native-audio-preview-12-2025"
    );
    assert_eq!(
        gemini::encode_setup_message("models/gemini-2.5-flash-native-audio-preview-12-2025", &cfg)
            ["setup"]["model"],
        "models/gemini-2.5-flash-native-audio-preview-12-2025"
    );
    assert_eq!(
        gemini::encode_setup_message("   ", &cfg)["setup"]["model"],
        GEMINI_LIVE_DEFAULT_MODEL
    );
}

#[tokio::test]
async fn gemini_connect_model_validation_thought_filtering_and_caption_dedup() {
    let key = SecretApiKey::new("AIzaSy-test-gemini-v4").expect("key");

    // Invalid config.model fails connect() before opening a transport session.
    let rejected_transport = MockTransport::new();
    let mut bad_backend = GeminiLiveBackend::with_transport(
        key.clone(),
        Some("ws://127.0.0.1:9915/bidi"),
        None,
        rejected_transport.clone(),
    );
    for invalid in [
        "models/../secret",
        "gemini%26key%3Dleak",
        "models/models/gemini-2.5",
        "gemini;drop",
    ] {
        assert!(
            bad_backend
                .connect(LiveTalkerConfig {
                    provider: LiveTalkerProvider::GeminiLive,
                    model: Some(invalid.to_owned()),
                    ..LiveTalkerConfig::default()
                })
                .await
                .is_err(),
            "must reject invalid Gemini model `{invalid}`"
        );
    }
    assert!(
        rejected_transport
            .captured_url
            .lock()
            .expect("url")
            .is_none()
    );

    let transport = MockTransport::new();
    let mut backend = GeminiLiveBackend::with_transport(
        key.clone(),
        Some("ws://127.0.0.1:9913/bidi"),
        None,
        transport.clone(),
    );
    let mut rx = backend
        .connect(LiveTalkerConfig {
            provider: LiveTalkerProvider::GeminiLive,
            model: Some("gemini-2.5-flash-native-audio-preview-09-2025".to_owned()),
            ..LiveTalkerConfig::default()
        })
        .await
        .expect("connect");
    let outbound = transport.outbound_json();
    assert_eq!(
        outbound[0]["setup"]["model"],
        "models/gemini-2.5-flash-native-audio-preview-09-2025"
    );
    assert_eq!(
        outbound[0]["setup"]["generationConfig"]["responseModalities"],
        json!(["AUDIO"])
    );
    assert_eq!(outbound[0]["setup"]["outputAudioTranscription"], json!({}));

    // Same frame with thought part + duplicate modelTurn text + outputTranscription + audio:
    // thought is ignored, duplicate modelTurn text is suppressed, audio & outputTranscription emit once.
    transport.push_server_frame(json!({
        "serverContent": {
            "outputTranscription": { "text": "Checking your build" },
            "modelTurn": {
                "parts": [
                    { "text": "Internal reasoning trace", "thought": true },
                    { "text": "Checking your build" },
                    {
                        "inlineData": {
                            "mimeType": "audio/pcm;rate=24000",
                            "data": BASE64_STANDARD.encode([1u8, 2, 3, 4])
                        }
                    }
                ]
            }
        }
    }));
    // Follow-up frame in the same turn with modelTurn text + turnComplete must also suppress duplicate text.
    transport.push_server_frame(json!({
        "serverContent": {
            "turnComplete": true,
            "modelTurn": { "parts": [{ "text": "Duplicate turn-end text" }] }
        }
    }));
    // Next turn after turnComplete with ONLY non-thought modelTurn text falls back cleanly (while still filtering thought).
    transport.push_server_frame(json!({
        "serverContent": {
            "turnComplete": true,
            "modelTurn": {
                "parts": [
                    { "text": "Hidden thought", "thought": true },
                    { "text": "Fallback reply." }
                ]
            }
        }
    }));
    // Interrupted resets turn state and preserves BargedIn + stop phrase.
    transport.push_server_frame(json!({
        "serverContent": {
            "outputTranscription": { "text": "Interrupted start" }
        }
    }));
    transport.push_server_frame(json!({
        "serverContent": {
            "interrupted": true,
            "inputTranscription": { "text": "stop everything", "finished": true }
        }
    }));
    transport.push_server_frame(json!({
        "serverContent": {
            "turnComplete": true,
            "modelTurn": { "parts": [{ "text": "After interrupt fallback." }] }
        }
    }));

    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "Checking your build".to_owned(),
            is_final: false,
        }
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantAudioPcm24k(vec![1, 2, 3, 4])
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "Fallback reply.".to_owned(),
            is_final: true,
        }
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "Interrupted start".to_owned(),
            is_final: false,
        }
    );
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::BargedIn);
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::UserTranscript {
            text: "stop everything".to_owned(),
            is_final: true,
        }
    );
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::StoppedByVoice);
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "After interrupt fallback.".to_owned(),
            is_final: true,
        }
    );
    backend.close().await.expect("close");

    let t_default = MockTransport::new();
    let mut b_default = GeminiLiveBackend::with_transport(
        key,
        Some("ws://127.0.0.1:9914/bidi"),
        None,
        t_default.clone(),
    );
    let _rx_def = b_default
        .connect(LiveTalkerConfig {
            provider: LiveTalkerProvider::GeminiLive,
            model: Some("  ".to_owned()),
            ..LiveTalkerConfig::default()
        })
        .await
        .expect("connect default");
    assert_eq!(
        t_default.outbound_json()[0]["setup"]["model"],
        GEMINI_LIVE_DEFAULT_MODEL
    );
    b_default.close().await.expect("close");
}

#[tokio::test]
async fn gemini_and_openai_reconnect_without_close_emit_no_spurious_closed() {
    let mut gemini = GeminiLiveBackend::with_transport(
        SecretApiKey::new("gemini-key").unwrap(),
        None,
        None,
        MockTransport::new(),
    );
    let _rx1 = gemini
        .connect(LiveTalkerConfig::default())
        .await
        .expect("first connect");
    let mut rx2 = gemini
        .connect(LiveTalkerConfig::default())
        .await
        .expect("second connect");
    tokio::task::yield_now().await;
    assert!(
        rx2.try_recv().is_err(),
        "reconnecting Gemini must not emit spurious Closed from prior reader_task"
    );

    let mut openai = OpenAiRealtimeBackend::with_transport(
        SecretApiKey::new("openai-key").unwrap(),
        None,
        None,
        MockTransport::new(),
    );
    let _orx1 = openai
        .connect(LiveTalkerConfig::default())
        .await
        .expect("first connect");
    let mut orx2 = openai
        .connect(LiveTalkerConfig::default())
        .await
        .expect("second connect");
    tokio::task::yield_now().await;
    assert!(
        orx2.try_recv().is_err(),
        "reconnecting OpenAI must not emit spurious Closed from prior reader_task"
    );
}
