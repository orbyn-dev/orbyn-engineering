//! Live voice turn-detection engine pairing an 8-second 16 kHz audio ring buffer
//! with [`HybridTurnDetector`] (Tier 1 heuristic + optional Tier 2 Smart Turn v3 ONNX).

use std::path::PathBuf;
use std::time::Instant;

use orbyn_voice::{
    AdaptiveSpeechVad, AudioRingBuffer8s, HybridTurnDetector, LiveTurnEagerness,
    TURN_END_SILENCE_MAX_MS, TURN_END_SILENCE_MIN_MS, TurnContext, TurnDetector, VadDetector,
};

use super::build_resolver;

const SMART_TURN_EVAL_INTERVAL_MS: u64 = 200;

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
        te.clear();
        if !keep {
            vad.reset();
        }
    }
}

pub(super) struct LiveTurnEngine {
    ring: AudioRingBuffer8s,
    scratch: Vec<f32>,
    detector: HybridTurnDetector,
    last_eval_silence_ms: Option<u64>,
}

impl LiveTurnEngine {
    pub(super) fn for_live_loop(fast_for_test: bool, app_resources_dir: Option<PathBuf>) -> Self {
        let res = app_resources_dir.as_deref();
        let detector = if fast_for_test {
            HybridTurnDetector::default()
        } else {
            HybridTurnDetector::from_resolver_with_resources(&build_resolver(None, res), res)
        };
        Self {
            ring: AudioRingBuffer8s::new(),
            scratch: Vec::new(),
            detector,
            last_eval_silence_ms: None,
        }
    }
    pub(super) fn push_audio(&mut self, samples_16k: &[f32]) {
        if self.detector.has_acoustic_model() {
            self.ring.push_samples(samples_16k);
        }
    }
    pub(super) fn clear(&mut self) {
        self.ring.clear();
        self.last_eval_silence_ms = None;
    }
    pub(super) fn on_speech(&mut self) {
        self.last_eval_silence_ms = None;
    }
    pub(super) fn is_finished(
        &mut self,
        transcript: &str,
        silence_ms: u64,
        eagerness: LiveTurnEagerness,
        base_silence_ms: u32,
        energy_slope: f32,
    ) -> bool {
        let ac = self.detector.has_acoustic_model()
            && !self.ring.is_empty()
            && (u64::from(TURN_END_SILENCE_MIN_MS)..u64::from(TURN_END_SILENCE_MAX_MS))
                .contains(&silence_ms);
        let throttled = self
            .last_eval_silence_ms
            .is_some_and(|p| silence_ms >= p && silence_ms - p < SMART_TURN_EVAL_INTERVAL_MS);
        if ac && throttled {
            return false;
        }
        let audio_ring_16k = ac.then(|| {
            self.last_eval_silence_ms = Some(silence_ms);
            self.ring.snapshot_into(&mut self.scratch);
            self.scratch.as_slice()
        });
        let ctx = TurnContext {
            transcript,
            silence_ms,
            eagerness,
            base_silence_ms,
            energy_slope,
            audio_ring_16k,
        };
        self.detector.evaluate(&ctx).is_finished()
    }
}
