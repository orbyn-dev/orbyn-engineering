use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::json;

use crate::live::gemini::{self, GEMINI_LIVE_DEFAULT_MODEL, GeminiLiveBackend};
use crate::live::openai::{self, OPENAI_REALTIME_DEFAULT_MODEL, OpenAiRealtimeBackend};
use crate::live::tests::MockTransport;
use crate::live::{
    LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider, LiveToolSpec,
    LiveTurnDetectionMode, LiveTurnEagerness, SecretApiKey,
};

#[test]
fn openai_semantic_vad_encodes_all_eagerness_levels_and_omits_silence_duration() {
    assert_eq!(OPENAI_REALTIME_DEFAULT_MODEL, "gpt-realtime");

    for (eagerness, expected) in [
        (LiveTurnEagerness::Low, "low"),
        (LiveTurnEagerness::Auto, "auto"),
        (LiveTurnEagerness::Medium, "medium"),
        (LiveTurnEagerness::High, "high"),
    ] {
        let cfg = LiveTalkerConfig {
            provider: LiveTalkerProvider::OpenAiRealtime,
            turn_detection: LiveTurnDetectionMode::SemanticVad,
            turn_eagerness: eagerness,
            turn_end_silence_ms: Some(500),
            ..LiveTalkerConfig::default()
        };
        let td = &openai::encode_session_update(&cfg)["session"]["turn_detection"];
        assert_eq!(td["type"], "semantic_vad");
        assert_eq!(td["eagerness"], expected);
        assert_eq!(td["create_response"], true);
        assert_eq!(td["interrupt_response"], true);
        assert!(td.get("silence_duration_ms").is_none());
    }

    let default_frame = openai::encode_session_update(&LiveTalkerConfig::default());
    assert_eq!(
        default_frame["session"]["turn_detection"],
        json!({
            "type": "semantic_vad",
            "eagerness": "auto",
            "create_response": true,
            "interrupt_response": true,
        })
    );
}

#[test]
fn openai_server_vad_encodes_interrupt_response_and_optional_clamped_silence() {
    let without_silence = LiveTalkerConfig {
        provider: LiveTalkerProvider::OpenAiRealtime,
        turn_detection: LiveTurnDetectionMode::ServerVad,
        turn_end_silence_ms: None,
        ..LiveTalkerConfig::default()
    };
    let td = &openai::encode_session_update(&without_silence)["session"]["turn_detection"];
    assert_eq!(td["type"], "server_vad");
    assert_eq!(td["create_response"], true);
    assert_eq!(td["interrupt_response"], true);
    assert!(td.get("eagerness").is_none());
    assert!(td.get("silence_duration_ms").is_none());

    let with_silence = LiveTalkerConfig {
        turn_end_silence_ms: Some(200),
        ..without_silence
    };
    let td_clamped = &openai::encode_session_update(&with_silence)["session"]["turn_detection"];
    assert_eq!(td_clamped["type"], "server_vad");
    assert_eq!(td_clamped["interrupt_response"], true);
    assert_eq!(td_clamped["silence_duration_ms"], 400);
}

#[tokio::test]
async fn openai_model_override_precedence_barge_in_and_async_tool_output() {
    let key = SecretApiKey::new("sk-test-openai-v4").expect("key");

    let default_url = openai::build_endpoint_url(None, None).expect("default url");
    assert_eq!(
        default_url,
        "wss://api.openai.com/v1/realtime?model=gpt-realtime"
    );
    assert!(openai::build_endpoint_url(None, Some("gpt-realtime&key=leak")).is_err());
    assert!(openai::build_endpoint_url(None, Some("gpt realtime")).is_err());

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
    assert_eq!(
        outbound[0]["session"]["turn_detection"]["type"],
        "semantic_vad"
    );
    assert_eq!(
        outbound[0]["session"]["turn_detection"]["eagerness"],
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
fn gemini_setup_encodes_output_transcription_and_non_blocking_vs_blocking_tools() {
    assert_eq!(
        GEMINI_LIVE_DEFAULT_MODEL,
        "models/gemini-2.5-flash-native-audio-preview"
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
        "models/gemini-2.5-flash-native-audio-preview"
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
        gemini::encode_setup_message("gemini-2.5-flash-native-audio-preview", &cfg)["setup"]["model"],
        "models/gemini-2.5-flash-native-audio-preview"
    );
    assert_eq!(
        gemini::encode_setup_message("models/gemini-2.5-flash-native-audio-preview", &cfg)["setup"]
            ["model"],
        "models/gemini-2.5-flash-native-audio-preview"
    );
    assert_eq!(
        gemini::encode_setup_message("   ", &cfg)["setup"]["model"],
        GEMINI_LIVE_DEFAULT_MODEL
    );
}

#[tokio::test]
async fn gemini_connect_model_override_and_output_transcription_captions() {
    let key = SecretApiKey::new("AIzaSy-test-gemini-v4").expect("key");
    let transport = MockTransport::new();
    let mut backend = GeminiLiveBackend::with_transport(
        key.clone(),
        Some("ws://127.0.0.1:9913/bidi"),
        None,
        transport.clone(),
    );

    let cfg = LiveTalkerConfig {
        provider: LiveTalkerProvider::GeminiLive,
        model: Some("gemini-2.5-flash-native-audio-preview-09-2025".to_owned()),
        ..LiveTalkerConfig::default()
    };
    let mut rx = backend.connect(cfg).await.expect("connect");
    let outbound = transport.outbound_json();
    assert_eq!(
        outbound[0]["setup"]["model"],
        "models/gemini-2.5-flash-native-audio-preview-09-2025"
    );
    assert_eq!(outbound[0]["setup"]["outputAudioTranscription"], json!({}));

    transport.push_server_frame(json!({
        "serverContent": {
            "outputTranscription": { "text": "Checking your build" },
            "modelTurn": {
                "parts": [{
                    "inlineData": {
                        "mimeType": "audio/pcm;rate=24000",
                        "data": BASE64_STANDARD.encode([1u8, 2, 3, 4])
                    }
                }]
            }
        }
    }));
    transport.push_server_frame(json!({
        "serverContent": { "outputTranscription": { "text": " right now.", "finished": true } }
    }));
    transport.push_server_frame(json!({
        "serverContent": { "outputTranscription": { "text": "   ", "finished": true } }
    }));
    transport.push_server_frame(json!({
        "serverContent": {
            "turnComplete": true,
            "outputTranscription": { "text": "All tests passed." }
        }
    }));
    transport.push_server_frame(json!({
        "serverContent": {
            "interrupted": true,
            "inputTranscription": { "text": "stop everything", "finished": true }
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
            text: " right now.".to_owned(),
            is_final: true,
        }
    );
    assert_eq!(
        rx.recv().await.unwrap(),
        LiveTalkerEvent::AssistantText {
            text: "All tests passed.".to_owned(),
            is_final: true,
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
