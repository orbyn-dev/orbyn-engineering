//! Tier 1 semantic End-of-Turn (EOT) detection, optional Tier 2 Smart Turn v3 ONNX
//! acoustic+semantic turn detection, and adaptive barge-in gating.

pub mod barge_in;
pub mod heuristic;
pub mod mel;
#[cfg(unix)]
mod ort_ffi;
pub mod smart_turn_onnx;
#[cfg(test)]
mod tests;

pub use barge_in::{
    AdaptiveBargeInConfig, AdaptiveBargeInGate, BargeInAction, is_passive_backchannel,
    should_interrupt_on_partial, substantive_word_count,
};
pub use heuristic::HeuristicTurnDetector;
pub use mel::{
    AudioRingBuffer8s, SMART_TURN_SAMPLE_RATE_HZ, SMART_TURN_WINDOW_SAMPLES, WHISPER_HOP_LENGTH,
    WHISPER_MEL_LEN, WHISPER_N_FFT, WHISPER_N_FRAMES, WHISPER_N_MELS, extract_whisper_mel_80x800,
};
pub use smart_turn_onnx::{
    DynamicOnnxSmartTurn, HybridTurnDetector, ONNXRUNTIME_LIB_ENV_VAR, SmartTurnModel,
    TURN_BACKEND_HEURISTIC, TURN_BACKEND_SMART_TURN_ONNX,
};

use crate::live::LiveTurnEagerness;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TurnDecision {
    Finished,
    HoldOpen { wait_ms: u32 },
    Unfinished { wait_ms: u32 },
}

impl TurnDecision {
    pub const fn is_finished(self) -> bool {
        matches!(self, Self::Finished)
    }
    pub const fn wait_ms(self) -> u32 {
        match self {
            Self::Finished => 0,
            Self::HoldOpen { wait_ms } | Self::Unfinished { wait_ms } => wait_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnContext<'a> {
    pub transcript: &'a str,
    pub silence_ms: u64,
    pub eagerness: LiveTurnEagerness,
    pub base_silence_ms: u32,
    pub energy_slope: f32,
    pub audio_ring_16k: Option<&'a [f32]>,
}

pub trait TurnDetector: Send + Sync {
    fn evaluate(&self, ctx: &TurnContext<'_>) -> TurnDecision;
    fn name(&self) -> &'static str;
}
