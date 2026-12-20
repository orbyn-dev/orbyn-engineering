use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Canonical sample rate expected by VAD and streaming ASR engines (16 kHz mono PCM).
pub const TARGET_SAMPLE_RATE_HZ: u32 = 16_000;

/// Nominal streaming frame duration in milliseconds (~160 ms per chunk).
pub const CHUNK_DURATION_MS: u32 = 160;

/// Number of 16 kHz mono samples in one 160 ms streaming chunk (`16_000 * 0.160`).
pub const CHUNK_SAMPLES: usize = 2_560;

/// Supported speech-to-text engine backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEngineKind {
    BuiltinSherpa,
    OsNative,
    Fake,
}

impl VoiceEngineKind {
    /// A model or OS framework alone does not provide a working live stream.
    /// Remove each restriction when its production recognizer is wired up.
    pub fn live_stream_error(self) -> Option<&'static str> {
        match self {
            Self::BuiltinSherpa => {
                Some("The built-in speech recognizer is unavailable in this build.")
            }
            Self::OsNative => Some("OS speech recognition is unavailable in this build."),
            Self::Fake => None,
        }
    }
}

impl fmt::Display for VoiceEngineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltinSherpa => f.write_str("builtin_sherpa"),
            Self::OsNative => f.write_str("os_native"),
            Self::Fake => f.write_str("fake"),
        }
    }
}

/// Explicit lifecycle state of a streaming voice session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceSessionState {
    Idle,
    Listening,
    Processing,
    Error,
}

/// Binary voice activity state emitted by a VAD detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VadState {
    Silence,
    Speech,
}

/// Single chunk of mono floating-point PCM audio (`-1.0..=1.0`).
#[derive(Debug, Clone, PartialEq)]
pub struct AudioFrame {
    pub samples: Vec<f32>,
    pub sample_rate_hz: u32,
    pub timestamp_ms: u64,
}

/// Incremental partial transcript emitted while an utterance is in progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartialTranscript {
    pub session_id: String,
    pub sequence: u64,
    pub text: String,
    pub is_stable: bool,
    pub elapsed_ms: u64,
}

/// Finalized transcript produced when an utterance completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalTranscript {
    pub session_id: String,
    pub text: String,
    pub duration_ms: u64,
    pub engine: VoiceEngineKind,
    pub locale: String,
}

/// Events broadcast by a [`crate::session::VoiceSession`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VoiceEvent {
    StateChanged {
        state: VoiceSessionState,
    },
    Vad {
        state: VadState,
        energy_rms: f32,
        timestamp_ms: u64,
    },
    Partial(PartialTranscript),
    Final(FinalTranscript),
    Error {
        message: String,
    },
}

/// Lightweight active-window metadata optionally attached to a routed voice turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveWindowContext {
    pub active_app_id: String,
    pub active_window_id: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
}

/// Routed voice turn payload ready for Chief of Staff consumption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTurnPayload {
    pub prompt: String,
    pub transcript: String,
    pub source: String,
    pub locale: String,
    pub engine: VoiceEngineKind,
    pub active_window: Option<ActiveWindowContext>,
}

/// User-facing voice pipeline configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub enabled: bool,
    pub engine: VoiceEngineKind,
    pub locale: String,
    pub hotkey: String,
    pub floating_pill: bool,
    pub tts_replies: bool,
    pub chunk_ms: u32,
    pub silence_hangover_ms: u32,
    pub vad_threshold: f32,
    pub model_dir: Option<PathBuf>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            engine: VoiceEngineKind::BuiltinSherpa,
            locale: "en-US".to_string(),
            hotkey: "Alt+Space".to_string(),
            floating_pill: true,
            tts_replies: false,
            chunk_ms: CHUNK_DURATION_MS,
            silence_hangover_ms: 640,
            vad_threshold: 0.015,
            model_dir: None,
        }
    }
}

impl VoiceConfig {
    /// Returns the number of 16 kHz mono samples corresponding to `chunk_ms`.
    pub fn chunk_samples(&self) -> usize {
        let ms = self.chunk_ms.max(20) as usize;
        ((TARGET_SAMPLE_RATE_HZ as usize) * ms) / 1_000
    }
}

/// Static capability descriptor reported by an ASR backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsrCapabilities {
    pub engine: VoiceEngineKind,
    pub streaming_partials: bool,
    pub offline: bool,
    pub requires_model_files: bool,
    pub supported_locales: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_expected_defaults() {
        let cfg = VoiceConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.engine, VoiceEngineKind::BuiltinSherpa);
        assert_eq!(cfg.locale, "en-US");
        assert_eq!(cfg.hotkey, "Alt+Space");
        assert!(cfg.floating_pill);
        assert!(!cfg.tts_replies);
        assert_eq!(cfg.chunk_ms, 160);
        assert_eq!(cfg.silence_hangover_ms, 640);
        assert!((cfg.vad_threshold - 0.015).abs() < f32::EPSILON);
        assert_eq!(cfg.model_dir, None);
        assert_eq!(cfg.chunk_samples(), CHUNK_SAMPLES);
    }

    #[test]
    fn voice_event_serializes_with_type_tag() {
        let ev = VoiceEvent::StateChanged {
            state: VoiceSessionState::Listening,
        };
        let json = serde_json::to_value(&ev).expect("serialize VoiceEvent");
        assert_eq!(json["type"], "state_changed");
        assert_eq!(json["state"], "listening");
    }
}
