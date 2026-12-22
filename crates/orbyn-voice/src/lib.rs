//! Streaming local voice capture, VAD, ASR, model verification, and TTS foundation for Orbyn.

pub mod asr;
pub mod audio;
pub mod error;
pub mod live;
pub mod models;
pub mod router;
pub mod session;
pub mod tts;
pub mod types;
pub mod vad;

pub use asr::{
    AsrStream, VoiceEngine, VoiceEngineResolution, VoiceEngineSource, resolve_voice_engine,
};
#[cfg(feature = "live-audio")]
pub use audio::CpalAudioSource;
pub use audio::{AudioSource, FakeAudioSource, resample_to_16k_mono};
pub use error::{VoiceError, VoiceResult};
pub use live::{
    FakeLiveTalkerBackend, FakeLiveTalkerHandle, GeminiLiveBackend, LiveTalkerBackend,
    LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider, LiveToolSpec, LocalHybridBackend,
    OpenAiRealtimeBackend, SecretApiKey, is_stop_phrase, redact_secret,
};
pub use models::{ModelDirResolver, VoiceModelManifest};
pub use router::{VoiceTranscriptRouter, is_protected_active_window, is_protected_voice_app};
pub use session::{StepOutcome, VoiceSession};
pub use tts::TtsEngine;
pub use types::{
    ActiveWindowContext, AsrCapabilities, AudioFrame, CHUNK_DURATION_MS, CHUNK_SAMPLES,
    FinalTranscript, PartialTranscript, TARGET_SAMPLE_RATE_HZ, VadState, VoiceConfig,
    VoiceEngineKind, VoiceEvent, VoiceSessionState, VoiceTurnPayload,
};
pub use vad::{AdaptiveSpeechVad, EnergyVad, SileroVad, VadDecision, VadDetector};
