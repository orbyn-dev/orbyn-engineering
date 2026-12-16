use std::path::{Path, PathBuf};

use crate::error::VoiceError;
use crate::models::{ModelDirResolver, SILERO_VAD_PACK_ID, VoiceModelManifest};
use crate::types::{VadState, VoiceConfig};

/// Canonical filename for the Silero VAD v5 ONNX weights.
pub const SILERO_VAD_MODEL_FILE: &str = "silero_vad.onnx";

/// Per-frame output from a [`VadDetector`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadDecision {
    pub state: VadState,
    pub energy_rms: f32,
    pub speech_started: bool,
    pub speech_ended: bool,
}

/// Stateful voice activity detector operating on 16 kHz mono PCM frames.
pub trait VadDetector: Send {
    /// Evaluates one frame of 16 kHz mono PCM samples at `timestamp_ms`.
    fn process_frame(&mut self, pcm_16k: &[f32], timestamp_ms: u64) -> VadDecision;

    /// Resets internal hangover and speech-tracking state between utterances.
    fn reset(&mut self);
}

/// Computes root-mean-square (RMS) amplitude of a PCM slice.
pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let v = s as f64;
            v * v
        })
        .sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

/// Deterministic RMS-energy VAD with configurable threshold and silence hangover.
#[derive(Debug, Clone)]
pub struct EnergyVad {
    threshold: f32,
    silence_hangover_ms: u32,
    in_speech: bool,
    silence_since_ms: Option<u64>,
}

impl EnergyVad {
    /// Creates an energy-based VAD with the given RMS threshold and trailing hangover.
    pub fn new(threshold: f32, silence_hangover_ms: u32) -> Self {
        Self {
            threshold: threshold.max(0.0),
            silence_hangover_ms,
            in_speech: false,
            silence_since_ms: None,
        }
    }

    /// Creates an `EnergyVad` from a [`VoiceConfig`].
    pub fn from_config(config: &VoiceConfig) -> Self {
        Self::new(config.vad_threshold, config.silence_hangover_ms)
    }
}

impl VadDetector for EnergyVad {
    fn process_frame(&mut self, pcm_16k: &[f32], timestamp_ms: u64) -> VadDecision {
        let energy_rms = compute_rms(pcm_16k);
        let is_loud = energy_rms >= self.threshold;

        if !self.in_speech {
            if is_loud {
                self.in_speech = true;
                self.silence_since_ms = None;
                VadDecision {
                    state: VadState::Speech,
                    energy_rms,
                    speech_started: true,
                    speech_ended: false,
                }
            } else {
                VadDecision {
                    state: VadState::Silence,
                    energy_rms,
                    speech_started: false,
                    speech_ended: false,
                }
            }
        } else if is_loud {
            self.silence_since_ms = None;
            VadDecision {
                state: VadState::Speech,
                energy_rms,
                speech_started: false,
                speech_ended: false,
            }
        } else {
            let silence_since = *self.silence_since_ms.get_or_insert(timestamp_ms);
            if timestamp_ms.saturating_sub(silence_since) >= self.silence_hangover_ms as u64 {
                self.in_speech = false;
                self.silence_since_ms = None;
                VadDecision {
                    state: VadState::Silence,
                    energy_rms,
                    speech_started: false,
                    speech_ended: true,
                }
            } else {
                VadDecision {
                    state: VadState::Speech,
                    energy_rms,
                    speech_started: false,
                    speech_ended: false,
                }
            }
        }
    }

    fn reset(&mut self) {
        self.in_speech = false;
        self.silence_since_ms = None;
    }
}

/// Silero VAD v5 detector with automatic model resolution, SHA-256 verification,
/// and graceful fallback to [`EnergyVad`] when ONNX weights or runtime are unavailable.
#[derive(Debug, Clone)]
pub struct SileroVad {
    fallback: EnergyVad,
    model_path: Option<PathBuf>,
    onnx_loaded: bool,
}

impl SileroVad {
    /// Attempts to resolve and verify `silero_vad.onnx` via [`ModelDirResolver`].
    ///
    /// Never fails when model weights or an ONNX runtime are absent; in that case
    /// [`Self::is_onnx_loaded`] returns `false` and frames are classified by [`EnergyVad`].
    pub fn new(threshold: f32, silence_hangover_ms: u32, resolver: &ModelDirResolver) -> Self {
        let fallback = EnergyVad::new(threshold, silence_hangover_ms);
        let model_path = resolve_and_verify_silero(resolver);
        // ONNX Runtime is optional and not linked in default builds; keep `onnx_loaded = false`
        // until a native ONNX session is actually initialized, while recording verified weights.
        let onnx_loaded = false;

        if let Some(ref path) = model_path {
            tracing::debug!(
                path = %path.display(),
                onnx_loaded,
                "Silero VAD weights verified; using deterministic energy fallback when ONNX runtime is inactive"
            );
        }

        Self {
            fallback,
            model_path,
            onnx_loaded,
        }
    }

    /// Creates a [`SileroVad`] using the model search order from [`VoiceConfig`].
    pub fn from_config(config: &VoiceConfig) -> Self {
        let resolver = ModelDirResolver::new(config.model_dir.clone());
        Self::new(config.vad_threshold, config.silence_hangover_ms, &resolver)
    }

    /// Returns `true` when an ONNX Silero VAD session is actively loaded.
    pub fn is_onnx_loaded(&self) -> bool {
        self.onnx_loaded
    }

    /// Returns the verified path to `silero_vad.onnx` if found on disk.
    pub fn model_path(&self) -> Option<&Path> {
        self.model_path.as_deref()
    }
}

impl VadDetector for SileroVad {
    fn process_frame(&mut self, pcm_16k: &[f32], timestamp_ms: u64) -> VadDecision {
        self.fallback.process_frame(pcm_16k, timestamp_ms)
    }

    fn reset(&mut self) {
        self.fallback.reset();
    }
}

fn resolve_and_verify_silero(resolver: &ModelDirResolver) -> Option<PathBuf> {
    let manifest = match VoiceModelManifest::load_embedded() {
        Ok(manifest) => manifest,
        Err(err) => {
            tracing::warn!(
                error = %err,
                "failed to load embedded voice model manifest; falling back to EnergyVad"
            );
            return None;
        }
    };

    match manifest.resolve_pack(SILERO_VAD_PACK_ID, resolver) {
        Ok(verified) => verified
            .file_by_role("vad")
            .or_else(|| verified.files.first().map(|f| f.path.as_path()))
            .map(Path::to_path_buf),
        Err(VoiceError::ModelMissing { .. }) => None,
        Err(err) => {
            tracing::warn!(
                error = %err,
                "Silero VAD verification failed; falling back to EnergyVad"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::FakeAudioSource;

    #[test]
    fn energy_vad_detects_speech_start_hangover_and_end() {
        let mut vad = EnergyVad::new(0.05, 320);
        let silence = FakeAudioSource::silence_ms(160);
        let speech = FakeAudioSource::sine_wave_ms(440.0, 0.25, 160);

        let d0 = vad.process_frame(&silence, 0);
        assert_eq!(d0.state, VadState::Silence);
        assert!(!d0.speech_started && !d0.speech_ended);

        let d1 = vad.process_frame(&speech, 160);
        assert_eq!(d1.state, VadState::Speech);
        assert!(d1.speech_started);
        assert!(!d1.speech_ended);

        // First silent frame starts hangover clock (0 ms elapsed < 320 ms).
        let d2 = vad.process_frame(&silence, 320);
        assert_eq!(d2.state, VadState::Speech);
        assert!(!d2.speech_ended);

        // Second silent frame (160 ms elapsed < 320 ms).
        let d3 = vad.process_frame(&silence, 480);
        assert_eq!(d3.state, VadState::Speech);
        assert!(!d3.speech_ended);

        // Third silent frame (320 ms elapsed >= 320 ms) ends speech cleanly.
        let d4 = vad.process_frame(&silence, 640);
        assert_eq!(d4.state, VadState::Silence);
        assert!(d4.speech_ended);
    }

    #[test]
    fn silero_vad_falls_back_cleanly_when_model_missing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let resolver = ModelDirResolver::new(Some(tmp.path().to_path_buf()));
        let mut vad = SileroVad::new(0.05, 320, &resolver);

        assert!(!vad.is_onnx_loaded());
        assert!(vad.model_path().is_none());

        let speech = FakeAudioSource::sine_wave_ms(440.0, 0.25, 160);
        let d = vad.process_frame(&speech, 0);
        assert_eq!(d.state, VadState::Speech);
        assert!(d.speech_started);
    }

    #[test]
    fn silero_vad_rejects_tampered_model_and_falls_back_to_energy_vad() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(tmp.path().join(SILERO_VAD_MODEL_FILE), b"tampered-weights")
            .expect("write tampered model");
        let resolver =
            ModelDirResolver::with_overrides(Some(tmp.path().to_path_buf()), None, None, None);
        let mut vad = SileroVad::new(0.05, 320, &resolver);

        assert!(!vad.is_onnx_loaded());
        assert!(vad.model_path().is_none());

        let speech = FakeAudioSource::sine_wave_ms(440.0, 0.25, 160);
        let d = vad.process_frame(&speech, 0);
        assert_eq!(d.state, VadState::Speech);
        assert!(d.speech_started);
    }
}
