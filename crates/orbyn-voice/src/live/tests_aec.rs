use std::sync::Arc;

use crate::audio::FakeAudioSource;
use crate::live::{
    LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider,
    LiveTurnDetectionMode, gemini, local_hybrid::LocalHybridBackend, openai,
};
use crate::playback::f32_to_pcm16_le;
use crate::tts::FakeTtsEngine;

#[tokio::test]
async fn local_hybrid_uses_exact_tts_completion_hardware_aec_and_clamped_rate() {
    let tts = Arc::new(FakeTtsEngine::new());
    let mut backend = LocalHybridBackend::new(tts.clone());
    let cfg = LiveTalkerConfig {
        provider: LiveTalkerProvider::LocalHybrid,
        locale: "en-GB".to_owned(),
        voice_name: Some("Daniel".to_owned()),
        tts_rate: Some(2.2),
        turn_end_silence_ms: Some(500),
        hardware_aec: true,
        ..LiveTalkerConfig::default()
    };
    let mut rx = backend.connect(cfg).await.expect("connect");
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::Listening);
    assert_eq!(
        backend.aec_mode(),
        crate::vad::AecMode::HardwareVoiceProcessing
    );

    backend.send_text("Ready to deploy.").await.expect("speak");
    let _ = rx.recv().await.unwrap();
    assert!(backend.is_assistant_speaking());
    let rec = tts.detailed_utterances();
    assert_eq!(rec[0].locale.as_deref(), Some("en-GB"));
    assert_eq!(rec[0].voice_name.as_deref(), Some("Daniel"));
    assert_eq!(rec[0].rate, Some(1.5));

    tts.finish_speaking();
    assert!(!backend.is_assistant_speaking());

    backend.send_text("Speaking again.").await.expect("speak 2");
    let _ = rx.recv().await.unwrap();
    let moderate = f32_to_pcm16_le(&FakeAudioSource::sine_wave_ms(500.0, 0.12, 160));
    backend.send_audio_pcm16(&moderate, 16_000).await.unwrap();
    assert!(!backend.is_assistant_speaking());
    assert_eq!(rx.recv().await.unwrap(), LiveTalkerEvent::BargedIn);
}

#[test]
fn gemini_and_openai_setup_encode_locale_clamped_rate_and_turn_end_silence() {
    let cfg = LiveTalkerConfig {
        provider: LiveTalkerProvider::OpenAiRealtime,
        locale: "fr-FR".to_owned(),
        voice_name: Some("coral".to_owned()),
        tts_rate: Some(0.4),
        turn_end_silence_ms: Some(3_000),
        turn_detection: LiveTurnDetectionMode::ServerVad,
        ..LiveTalkerConfig::default()
    };
    let oa = openai::encode_session_update(&cfg);
    assert_eq!(oa["session"]["type"], "realtime");
    assert_eq!(
        oa["session"]["output_modalities"],
        serde_json::json!(["audio"])
    );
    assert_eq!(oa["session"]["audio"]["output"]["speed"], 0.75);
    assert_eq!(
        oa["session"]["audio"]["input"]["transcription"]["language"],
        "fr"
    );
    assert_eq!(
        oa["session"]["audio"]["input"]["turn_detection"]["silence_duration_ms"],
        2_500
    );

    let gm = gemini::encode_setup_message("gemini-2.5-flash-native-audio-preview-12-2025", &cfg);
    assert_eq!(
        gm["setup"]["generationConfig"]["speechConfig"]["languageCode"],
        "fr-FR"
    );

    let auto_cfg = LiveTalkerConfig {
        locale: "auto".to_owned(),
        ..LiveTalkerConfig::default()
    };
    assert!(
        openai::encode_session_update(&auto_cfg)["session"]["audio"]["input"]["transcription"]
            .get("language")
            .is_none()
    );
    assert!(
        gemini::encode_setup_message("gemini-2.5-flash-native-audio-preview-12-2025", &auto_cfg)
            ["setup"]["generationConfig"]
            .get("speechConfig")
            .is_none()
    );
}

#[test]
fn turn_notice_event_serializes_tagged_snake_case_and_round_trips() {
    use super::VoiceTurnNoticeKind;

    for (kind, wire) in [
        (VoiceTurnNoticeKind::Merged, "merged"),
        (VoiceTurnNoticeKind::Steered, "steered"),
        (VoiceTurnNoticeKind::Queued, "queued"),
        (VoiceTurnNoticeKind::Thinking, "thinking"),
        (
            VoiceTurnNoticeKind::WorkingInBackground,
            "working_in_background",
        ),
        (VoiceTurnNoticeKind::WaitingForMore, "waiting_for_more"),
    ] {
        let ev = LiveTalkerEvent::TurnNotice {
            kind,
            message: "status".to_owned(),
        };
        let encoded = serde_json::to_value(&ev).expect("serialize turn_notice");
        assert_eq!(
            encoded,
            serde_json::json!({ "type": "turn_notice", "kind": wire, "message": "status" })
        );
        let decoded: LiveTalkerEvent = serde_json::from_value(encoded).expect("deserialize");
        assert_eq!(decoded, ev);
    }
}
