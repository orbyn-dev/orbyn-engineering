//! Voice plugin configuration, status, and transcript event contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
#[derive(Default)]
pub enum VoiceEngineKind {
    #[default]
    BuiltinSherpa,
    OsNative,
}
}

wire_enum! {
#[derive(Default)]
pub enum VoiceInputMode {
    #[default]
    Dictation,
    PushToTalk,
    Continuous,
}
}

wire_enum! {
#[derive(Default)]
pub enum LiveTalkerProvider {
    #[default]
    LocalHybrid,
    GeminiLive,
    #[serde(rename = "openai_realtime")]
    OpenAiRealtime,
}
}

wire! {
pub struct VoiceConfig {
    pub enabled: bool,
    pub engine: VoiceEngineKind,
    pub hotkey: String,
    pub floating_pill: bool,
    pub tts_replies: bool,
    pub include_active_window_default: bool,
    #[serde(default)]
    pub mode: VoiceInputMode,
    #[serde(default)]
    pub live_provider: LiveTalkerProvider,
}
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            engine: VoiceEngineKind::BuiltinSherpa,
            hotkey: "Option+Shift+Space".into(),
            floating_pill: true,
            tts_replies: false,
            include_active_window_default: false,
            mode: VoiceInputMode::Dictation,
            live_provider: LiveTalkerProvider::LocalHybrid,
        }
    }
}

wire! {
pub struct VoiceStatus {
    pub ready: bool,
    pub engine: VoiceEngineKind,
    pub model_installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model_name: Option<String>,
    pub listening: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}
}

wire! {
pub struct VoiceTranscriptEvent {
    pub session_id: String,
    pub text: String,
    pub is_final: bool,
    pub vad_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub active_app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub active_window_id: Option<String>,
}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_config_defaults() {
        let cfg = VoiceConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.engine, VoiceEngineKind::BuiltinSherpa);
        assert_eq!(cfg.hotkey, "Option+Shift+Space");
        assert!(cfg.floating_pill);
        assert!(!cfg.tts_replies);
        assert!(!cfg.include_active_window_default);
        assert_eq!(cfg.mode, VoiceInputMode::Dictation);
        assert_eq!(cfg.live_provider, LiveTalkerProvider::LocalHybrid);
    }

    #[test]
    fn voice_types_round_trip() {
        let cfg = VoiceConfig {
            enabled: false,
            engine: VoiceEngineKind::OsNative,
            hotkey: "Control+Space".into(),
            floating_pill: false,
            tts_replies: true,
            include_active_window_default: true,
            mode: VoiceInputMode::Continuous,
            live_provider: LiveTalkerProvider::GeminiLive,
        };
        let encoded = serde_json::to_string(&cfg).unwrap();
        let decoded: VoiceConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, cfg);

        // Backward compatibility: stored VoiceConfig JSON without `mode` or `live_provider` defaults cleanly.
        let legacy_json = r#"{
            "enabled": true,
            "engine": "os_native",
            "hotkey": "Option+Shift+Space",
            "floating_pill": true,
            "tts_replies": false,
            "include_active_window_default": false
        }"#;
        let legacy_decoded: VoiceConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy_decoded.mode, VoiceInputMode::Dictation);
        assert_eq!(
            legacy_decoded.live_provider,
            LiveTalkerProvider::LocalHybrid
        );

        let status = VoiceStatus {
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

        let event = VoiceTranscriptEvent {
            session_id: "vs_1".into(),
            text: "open terminal".into(),
            is_final: true,
            vad_active: false,
            active_app_id: Some("com.apple.Terminal".into()),
            active_window_id: Some("win_1".into()),
        };
        let encoded = serde_json::to_string(&event).unwrap();
        let decoded: VoiceTranscriptEvent = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, event);
    }

    #[test]
    fn empty_object_fails_voice_config_deserialization() {
        assert!(serde_json::from_str::<VoiceConfig>("{}").is_err());
    }
}
