//! Streaming local voice capture, VAD, ASR, model verification, and TTS foundation for Orbyn.

pub mod asr;
pub mod audio;
pub mod error;
pub mod live;
pub mod models;
pub mod playback;
pub mod router;
pub mod session;
pub mod tts;
pub mod tts_neural;
pub mod turn_detector;
pub mod types;
pub mod vad;

pub use asr::{
    AsrStream, VoiceEngine, VoiceEngineResolution, VoiceEngineSource, resolve_voice_engine,
};
#[cfg(feature = "live-audio")]
pub use audio::CpalAudioSource;
#[cfg(target_os = "macos")]
pub use audio::MacosVoiceProcessingAudioSource;
pub use audio::{AudioSource, FakeAudioSource, open_default_live_input, resample_to_16k_mono};
pub use error::{VoiceError, VoiceResult};
pub use live::{
    FakeLiveTalkerBackend, FakeLiveTalkerHandle, GeminiLiveBackend, LIVE_MODEL_MAX_LEN,
    LiveTalkerBackend, LiveTalkerConfig, LiveTalkerEvent, LiveTalkerProvider, LiveToolSpec,
    LiveTurnDetectionMode, LiveTurnEagerness, LocalHybridBackend, OpenAiRealtimeBackend,
    SecretApiKey, VoiceTurnNoticeKind, is_stop_phrase, redact_secret, validate_live_model_id,
};
pub use models::{ModelDirResolver, VoiceModelManifest};
#[cfg(feature = "live-audio")]
pub use playback::CpalAudioOutputSink;
pub use playback::{
    AudioOutputSink, MemoryAudioOutputSink, NoopAudioOutputSink, PLAYBACK_SAMPLE_RATE_HZ,
    f32_to_pcm16_le, open_default_output_sink, pcm16_le_to_f32, resample_mono,
};
pub use router::{VoiceTranscriptRouter, is_protected_active_window, is_protected_voice_app};
pub use session::{StepOutcome, VoiceSession};
pub use tts::{
    TTS_RATE_DEFAULT, TTS_RATE_MAX, TTS_RATE_MIN, TtsEngine, clamp_tts_rate, normalize_locale_hint,
};
pub use tts_neural::{FallbackTtsEngine, LocalNeuralTtsEngine, NeuralTtsSynthesizer};
pub use turn_detector::{
    AdaptiveBargeInConfig, AdaptiveBargeInGate, AudioRingBuffer8s, BargeInAction,
    HeuristicTurnDetector, HybridTurnDetector, SmartTurnModel, TurnContext, TurnDecision,
    TurnDetector, is_passive_backchannel, should_interrupt_on_partial,
};
pub use types::{
    ActiveWindowContext, AsrCapabilities, AudioFrame, CHUNK_DURATION_MS, CHUNK_SAMPLES,
    FinalTranscript, PartialTranscript, TARGET_SAMPLE_RATE_HZ, VadState, VoiceConfig,
    VoiceEngineKind, VoiceEvent, VoiceSessionState, VoiceTurnPayload,
};
pub use vad::{
    AdaptiveSpeechVad, AecMode, EnergyVad, SileroVad, TURN_END_SILENCE_DEFAULT_MS,
    TURN_END_SILENCE_MAX_MS, TURN_END_SILENCE_MIN_MS, VadBackendKind, VadDecision, VadDetector,
    clamp_turn_end_silence_ms, compute_spectral_flatness,
};
