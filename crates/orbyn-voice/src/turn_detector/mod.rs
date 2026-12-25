//! Tier 1 semantic End-of-Turn (EOT) detection and adaptive barge-in gating.

pub mod barge_in;
pub mod heuristic;
#[cfg(test)]
mod tests;

pub use barge_in::{
    AdaptiveBargeInConfig, AdaptiveBargeInGate, BargeInAction, is_passive_backchannel,
    should_interrupt_on_partial, substantive_word_count,
};
pub use heuristic::HeuristicTurnDetector;

use crate::live::LiveTurnEagerness;

/// Semantic end-of-turn classification for a live user utterance.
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

/// Snapshot evaluated by a [`TurnDetector`] on trailing silence after speech onset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnContext<'a> {
    pub transcript: &'a str,
    pub silence_ms: u64,
    pub eagerness: LiveTurnEagerness,
    pub base_silence_ms: u32,
    pub energy_slope: f32,
}

/// Pluggable semantic end-of-turn detector (Tier 1 heuristic, Tier 2 local ONNX, etc.).
pub trait TurnDetector: Send + Sync {
    fn evaluate(&self, ctx: &TurnContext<'_>) -> TurnDecision;
    fn name(&self) -> &'static str;
}
