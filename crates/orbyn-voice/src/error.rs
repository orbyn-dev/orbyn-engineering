use std::path::PathBuf;

use thiserror::Error;

use crate::types::VoiceSessionState;

/// Convenience result alias for all `orbyn-voice` operations.
pub type VoiceResult<T> = Result<T, VoiceError>;

/// Structured error type for streaming voice capture, VAD, ASR, models, and TTS.
#[derive(Debug, Error)]
pub enum VoiceError {
    #[error("invalid voice session state: expected {expected}, actual {actual:?}")]
    InvalidState {
        expected: &'static str,
        actual: VoiceSessionState,
    },

    #[error("audio capture error: {0}")]
    Audio(String),

    #[error(
        "voice model pack '{pack_id}' is missing required files ({missing_files:?}); searched {searched_dirs:?}"
    )]
    ModelMissing {
        pack_id: String,
        missing_files: Vec<String>,
        searched_dirs: Vec<PathBuf>,
    },

    #[error("checksum mismatch for '{file}': expected {expected}, actual {actual}")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    #[error("voice model manifest error: {0}")]
    Manifest(String),

    #[error("voice runtime '{engine}' is unavailable: {detail}")]
    RuntimeUnavailable { engine: String, detail: String },

    #[error("unsupported platform: {0}")]
    UnsupportedPlatform(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("ASR error: {0}")]
    Asr(String),

    #[error("TTS error: {0}")]
    Tts(String),
}
