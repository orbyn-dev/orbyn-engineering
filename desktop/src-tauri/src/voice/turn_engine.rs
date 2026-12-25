//! Live voice turn-detection engine pairing an 8-second 16 kHz audio ring buffer
//! with [`HybridTurnDetector`] (Tier 1 heuristic + optional Tier 2 Smart Turn v3 ONNX).

use std::time::Instant;

use orbyn_voice::{
    AdaptiveSpeechVad, AudioRingBuffer8s, HybridTurnDetector, LiveTurnEagerness, TurnContext,
    TurnDetector, VadDetector,
};

#[derive(Default)]
pub(super) struct TurnBuf(
    pub(super) bool,
    pub(super) Option<u64>,
    pub(super) String,
    pub(super) String,
    pub(super) Option<Instant>,
);

impl TurnBuf {
    pub(super) fn clear(
        &mut self,
        vad: &mut AdaptiveSpeechVad,
        te: &mut LiveTurnEngine,
        keep: bool,
    ) {
        (self.0, self.1, self.4) = (keep, None, None);
        self.2.clear();
        self.3.clear();
        te.ring.clear();
        if !keep {
            vad.reset();
        }
    }
}

pub(super) struct LiveTurnEngine {
    ring: AudioRingBuffer8s,
    scratch: Vec<f32>,
    detector: HybridTurnDetector,
}

impl LiveTurnEngine {
    pub(super) fn for_live_loop(fast_for_test: bool) -> Self {
        Self {
            ring: AudioRingBuffer8s::new(),
            scratch: Vec::new(),
            detector: if fast_for_test {
                HybridTurnDetector::heuristic_only()
            } else {
                HybridTurnDetector::from_default_dirs()
            },
        }
    }

    pub(super) fn push_audio(&mut self, samples_16k: &[f32]) {
        if self.detector.has_acoustic_model() {
            self.ring.push_samples(samples_16k);
        }
    }

    pub(super) fn is_finished(
        &mut self,
        transcript: &str,
        silence_ms: u64,
        eagerness: LiveTurnEagerness,
        base_silence_ms: u32,
        energy_slope: f32,
    ) -> bool {
        let audio_ring_16k =
            (self.detector.has_acoustic_model() && !self.ring.is_empty()).then(|| {
                self.ring.snapshot_into(&mut self.scratch);
                self.scratch.as_slice()
            });
        self.detector
            .evaluate(&TurnContext {
                transcript,
                silence_ms,
                eagerness,
                base_silence_ms,
                energy_slope,
                audio_ring_16k,
            })
            .is_finished()
    }
}
