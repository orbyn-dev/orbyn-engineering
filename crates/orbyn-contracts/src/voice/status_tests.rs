use super::{VoiceEngineKind, VoiceStatus};

#[test]
fn voice_status_round_trips_with_and_without_capabilities() {
    let status = VoiceStatus {
        capabilities: None,
        ready: true,
        engine: VoiceEngineKind::BuiltinSherpa,
        model_installed: true,
        model_name: Some("sherpa-onnx-whisper-tiny.en".into()),
        listening: false,
        error: None,
    };
    let encoded = serde_json::to_string(&status).unwrap();
    assert!(!encoded.contains("error"));
    let decoded: VoiceStatus = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, status);
    assert!(!encoded.contains("capabilities"));
    let enabled = VoiceStatus {
        capabilities: Some(vec!["smart_dictation".into()]),
        ..status
    };
    let value = serde_json::to_value(&enabled).unwrap();
    assert_eq!(value["capabilities"][0], "smart_dictation");
    assert_eq!(
        serde_json::from_value::<VoiceStatus>(value).unwrap(),
        enabled
    );
}
