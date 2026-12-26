//! Voice plugin configuration, status, catalog, preview, and transcript event contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Minimum supported TTS playback speed multiplier.
pub const VOICE_TTS_RATE_MIN: f32 = 0.75;
/// Maximum supported TTS playback speed multiplier.
pub const VOICE_TTS_RATE_MAX: f32 = 1.5;
/// Default TTS playback speed multiplier.
pub const VOICE_TTS_RATE_DEFAULT: f32 = 1.0;

/// Minimum configurable turn-end silence window in milliseconds.
pub const VOICE_TURN_END_SILENCE_MIN_MS: u32 = 400;
/// Maximum configurable turn-end silence window in milliseconds.
pub const VOICE_TURN_END_SILENCE_MAX_MS: u32 = 900;
/// Default turn-end silence window in milliseconds.
pub const VOICE_TURN_END_SILENCE_DEFAULT_MS: u32 = 640;

/// Clamps a user-supplied TTS rate multiplier into `[0.75, 1.50]` (default `1.0`).
pub fn clamp_voice_tts_rate(rate: f32) -> f32 {
    if !rate.is_finite() {
        return VOICE_TTS_RATE_DEFAULT;
    }
    rate.clamp(VOICE_TTS_RATE_MIN, VOICE_TTS_RATE_MAX)
}

/// Clamps a user-supplied turn-end silence duration into `[400, 900]` ms.
pub fn clamp_voice_turn_end_silence_ms(ms: u32) -> u32 {
    ms.clamp(VOICE_TURN_END_SILENCE_MIN_MS, VOICE_TURN_END_SILENCE_MAX_MS)
}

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

wire_enum! {
#[derive(Default)]
pub enum LiveTurnDetectionMode {
    #[default]
    SemanticVad,
    ServerVad,
}
}

wire_enum! {
#[derive(Default)]
pub enum LiveTurnEagerness {
    Low,
    #[default]
    Auto,
    Medium,
    High,
}
}

wire_enum! {
#[derive(Default)]
pub enum VoiceRoutingMode {
    #[default]
    FastCompanion,
    DirectThread,
    /// Inherit the bound Team Chief chat model. No direct thread fallback.
    ChiefChat,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tts_rate: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub voice_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub turn_end_silence_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub live_turn_detection: Option<LiveTurnDetectionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub live_turn_eagerness: Option<LiveTurnEagerness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub live_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub routing_mode: Option<VoiceRoutingMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fast_talker_model: Option<String>,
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
            tts_rate: None,
            locale: None,
            voice_name: None,
            turn_end_silence_ms: None,
            live_turn_detection: None,
            live_turn_eagerness: None,
            live_model: None,
            routing_mode: None,
            fast_talker_model: None,
        }
    }
}

impl VoiceConfig {
    /// Returns the clamped effective TTS playback rate (`0.75..=1.50`, default `1.0`).
    pub fn effective_tts_rate(&self) -> f32 {
        self.tts_rate
            .map_or(VOICE_TTS_RATE_DEFAULT, clamp_voice_tts_rate)
    }

    /// Returns the trimmed effective locale (`"auto"` when unset or blank).
    pub fn effective_locale(&self) -> &str {
        self.locale
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("auto")
    }

    /// Returns the clamped effective turn-end silence duration (`400..=900` ms, default `640`).
    pub fn effective_turn_end_silence_ms(&self) -> u32 {
        self.turn_end_silence_ms.map_or(
            VOICE_TURN_END_SILENCE_DEFAULT_MS,
            clamp_voice_turn_end_silence_ms,
        )
    }

    /// Returns the effective Live Talker turn detection mode (default `SemanticVad`).
    pub fn effective_live_turn_detection(&self) -> LiveTurnDetectionMode {
        self.live_turn_detection.unwrap_or_default()
    }

    /// Returns the effective Live Talker semantic-VAD eagerness (default `Auto`).
    pub fn effective_live_turn_eagerness(&self) -> LiveTurnEagerness {
        self.live_turn_eagerness.unwrap_or_default()
    }

    /// Returns the trimmed explicit Live Talker model override, or `None` when unset or blank.
    pub fn effective_live_model(&self) -> Option<&str> {
        self.live_model
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    /// Returns the effective voice routing mode (default `FastCompanion`).
    pub fn effective_routing_mode(&self) -> VoiceRoutingMode {
        self.routing_mode.unwrap_or_default()
    }

    /// Returns the trimmed explicit Fast Companion model override, or `None` when unset or blank.
    pub fn effective_fast_talker_model(&self) -> Option<&str> {
        self.fast_talker_model
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }
}

wire! {
pub struct VoicePreset {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_bot: Option<String>,
    pub locale: String,
    pub sample_text: String,
}
}

wire! {
pub struct VoiceCatalog {
    pub voices: Vec<VoicePreset>,
    pub languages: Vec<String>,
    pub default_voice: String,
    pub default_speed: f32,
    pub default_tts_rate: f32,
    pub min_tts_rate: f32,
    pub max_tts_rate: f32,
    pub default_turn_end_silence_ms: u32,
    pub min_turn_end_silence_ms: u32,
    pub max_turn_end_silence_ms: u32,
    pub hardware_aec_supported: bool,
    pub vad_backend: String,
}
}

wire_enum! {
pub enum VoiceRefineLevel {
    Light,
    Balanced,
    Advanced,
}
}

wire_enum! {
pub enum VoiceRefineOutcome {
    Refined,
    Unchanged,
    Unavailable,
    Timeout,
    Unsafe,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct VoiceRefineRequest {
    pub text: String,
    pub level: VoiceRefineLevel,
    pub profile_id: String,
    #[ts(type = "number")]
    pub profile_revision: u64,
    pub model_id: String,
    pub allow_remote: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub glossary: Option<Vec<String>>,
}
}

wire! {
pub struct VoiceRefineResponse {
    pub text: String,
    pub outcome: VoiceRefineOutcome,
    pub elapsed_ms: u32,
}
}

wire! {
#[derive(Default)]
pub struct VoicePreviewRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub voice_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub speed: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<String>,
}
}

wire! {
pub struct VoicePreviewResponse {
    pub ok: bool,
    pub spoken: bool,
    pub played: bool,
    pub voice_id: String,
    pub voice_name: String,
    pub locale: String,
    pub tts_rate: f32,
    pub sample_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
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
        assert_eq!(cfg.live_turn_detection, None);
        assert_eq!(cfg.live_turn_eagerness, None);
        assert_eq!(cfg.live_model, None);
        assert_eq!(cfg.routing_mode, None);
        assert_eq!(cfg.fast_talker_model, None);
        assert_eq!(
            cfg.effective_live_turn_detection(),
            LiveTurnDetectionMode::SemanticVad
        );
        assert_eq!(cfg.effective_live_turn_eagerness(), LiveTurnEagerness::Auto);
        assert_eq!(cfg.effective_live_model(), None);
        assert_eq!(
            cfg.effective_routing_mode(),
            VoiceRoutingMode::FastCompanion
        );
        assert_eq!(cfg.effective_fast_talker_model(), None);

        let encoded = serde_json::to_string(&cfg).unwrap();
        assert!(!encoded.contains("live_turn_detection"));
        assert!(!encoded.contains("live_turn_eagerness"));
        assert!(!encoded.contains("live_model"));
        assert!(!encoded.contains("routing_mode"));
        assert!(!encoded.contains("fast_talker_model"));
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
            tts_rate: Some(1.25),
            locale: Some("en-GB".into()),
            voice_name: Some("Puck".into()),
            turn_end_silence_ms: Some(500),
            live_turn_detection: Some(LiveTurnDetectionMode::ServerVad),
            live_turn_eagerness: Some(LiveTurnEagerness::High),
            live_model: Some("  gpt-realtime  ".into()),
            routing_mode: Some(VoiceRoutingMode::DirectThread),
            fast_talker_model: Some("  gpt-4o-mini  ".into()),
        };
        let encoded = serde_json::to_string(&cfg).unwrap();
        assert!(encoded.contains(r#""live_turn_detection":"server_vad""#));
        assert!(encoded.contains(r#""live_turn_eagerness":"high""#));
        assert!(encoded.contains(r#""routing_mode":"direct_thread""#));
        let decoded: VoiceConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, cfg);
        assert!((decoded.effective_tts_rate() - 1.25).abs() < f32::EPSILON);
        assert_eq!(decoded.effective_locale(), "en-GB");
        assert_eq!(decoded.effective_turn_end_silence_ms(), 500);
        assert_eq!(
            decoded.effective_live_turn_detection(),
            LiveTurnDetectionMode::ServerVad
        );
        assert_eq!(
            decoded.effective_live_turn_eagerness(),
            LiveTurnEagerness::High
        );
        assert_eq!(decoded.effective_live_model(), Some("gpt-realtime"));
        assert_eq!(
            decoded.effective_routing_mode(),
            VoiceRoutingMode::DirectThread
        );
        assert_eq!(decoded.effective_fast_talker_model(), Some("gpt-4o-mini"));

        let blank_model = VoiceConfig {
            live_model: Some("   ".into()),
            fast_talker_model: Some("  \t ".into()),
            ..VoiceConfig::default()
        };
        assert_eq!(blank_model.effective_live_model(), None);
        assert_eq!(blank_model.effective_fast_talker_model(), None);

        assert!((clamp_voice_tts_rate(0.1) - 0.75).abs() < f32::EPSILON);
        assert!((clamp_voice_tts_rate(3.0) - 1.5).abs() < f32::EPSILON);
        assert!((clamp_voice_tts_rate(f32::NAN) - 1.0).abs() < f32::EPSILON);
        assert_eq!(clamp_voice_turn_end_silence_ms(100), 400);
        assert_eq!(clamp_voice_turn_end_silence_ms(2_000), 900);

        // Backward compatibility: stored VoiceConfig JSON without newer optional fields defaults cleanly.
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
        assert_eq!(legacy_decoded.live_turn_detection, None);
        assert_eq!(legacy_decoded.live_turn_eagerness, None);
        assert_eq!(legacy_decoded.live_model, None);
        assert_eq!(
            legacy_decoded.effective_live_turn_detection(),
            LiveTurnDetectionMode::SemanticVad
        );
        assert_eq!(
            legacy_decoded.effective_live_turn_eagerness(),
            LiveTurnEagerness::Auto
        );
        assert_eq!(legacy_decoded.effective_live_model(), None);

        // Pre-V4 JSON with mode/provider/tts fields but without V4 cloud live fields also decodes cleanly.
        let pre_v4_json = r#"{
            "enabled": true,
            "engine": "builtin_sherpa",
            "hotkey": "Option+Shift+Space",
            "floating_pill": true,
            "tts_replies": true,
            "include_active_window_default": false,
            "mode": "continuous",
            "live_provider": "openai_realtime",
            "tts_rate": 1.1,
            "locale": "en-US",
            "voice_name": "verse",
            "turn_end_silence_ms": 600
        }"#;
        let pre_v4: VoiceConfig = serde_json::from_str(pre_v4_json).unwrap();
        assert_eq!(pre_v4.live_provider, LiveTalkerProvider::OpenAiRealtime);
        assert_eq!(
            pre_v4.effective_live_turn_detection(),
            LiveTurnDetectionMode::SemanticVad
        );
        assert_eq!(
            pre_v4.effective_live_turn_eagerness(),
            LiveTurnEagerness::Auto
        );
        assert_eq!(pre_v4.effective_live_model(), None);
        assert_eq!(pre_v4.routing_mode, None);
        assert_eq!(pre_v4.fast_talker_model, None);
        assert_eq!(
            pre_v4.effective_routing_mode(),
            VoiceRoutingMode::FastCompanion
        );
        assert_eq!(pre_v4.effective_fast_talker_model(), None);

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
    fn live_turn_enums_wire_names_round_trip() {
        for (mode, expected) in [
            (LiveTurnDetectionMode::SemanticVad, r#""semantic_vad""#),
            (LiveTurnDetectionMode::ServerVad, r#""server_vad""#),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), expected);
            assert_eq!(
                serde_json::from_str::<LiveTurnDetectionMode>(expected).unwrap(),
                mode
            );
        }
        for (eagerness, expected) in [
            (LiveTurnEagerness::Low, r#""low""#),
            (LiveTurnEagerness::Auto, r#""auto""#),
            (LiveTurnEagerness::Medium, r#""medium""#),
            (LiveTurnEagerness::High, r#""high""#),
        ] {
            assert_eq!(serde_json::to_string(&eagerness).unwrap(), expected);
            assert_eq!(
                serde_json::from_str::<LiveTurnEagerness>(expected).unwrap(),
                eagerness
            );
        }
        for (mode, expected) in [
            (VoiceRoutingMode::ChiefChat, r#""chief_chat""#),
            (VoiceRoutingMode::FastCompanion, r#""fast_companion""#),
            (VoiceRoutingMode::DirectThread, r#""direct_thread""#),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), expected);
            assert_eq!(
                serde_json::from_str::<VoiceRoutingMode>(expected).unwrap(),
                mode
            );
        }
        assert!(serde_json::from_str::<LiveTurnDetectionMode>(r#""unknown_vad""#).is_err());
        assert!(serde_json::from_str::<LiveTurnEagerness>(r#""extreme""#).is_err());
        assert!(serde_json::from_str::<VoiceRoutingMode>(r#""unknown_mode""#).is_err());
    }

    #[test]
    fn empty_object_fails_voice_config_deserialization() {
        assert!(serde_json::from_str::<VoiceConfig>("{}").is_err());
    }

    #[test]
    fn voice_preview_request_accepts_canonical_fields_only() {
        let canonical: VoicePreviewRequest =
            serde_json::from_str(r#"{"voice_id":"sage","language":"en","speed":1.25,"text":"hi"}"#)
                .unwrap();
        assert_eq!(canonical.voice_id.as_deref(), Some("sage"));
        assert_eq!(canonical.language.as_deref(), Some("en"));
        assert_eq!(canonical.speed, Some(1.25));
        assert_eq!(canonical.text.as_deref(), Some("hi"));

        let legacy: VoicePreviewRequest =
            serde_json::from_str(r#"{"voice_name":"helix","locale":"en-GB","tts_rate":0.9}"#)
                .unwrap();
        assert_eq!(legacy, VoicePreviewRequest::default());
    }
}
