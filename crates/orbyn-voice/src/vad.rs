use std::path::{Path, PathBuf};

use crate::error::VoiceError;
use crate::models::{ModelDirResolver, SILERO_VAD_PACK_ID, VoiceModelManifest};
use crate::types::{VadState, VoiceConfig};

/// Canonical filename for the Silero VAD v5 ONNX weights.
pub const SILERO_VAD_MODEL_FILE: &str = "silero_vad.onnx";

/// Minimum zero-crossing rate expected for voiced/unvoiced human speech at 16 kHz.
const SPEECH_ZCR_MIN: f32 = 0.012;
/// Maximum zero-crossing rate expected for human speech at 16 kHz (rejects broadband fan hiss).
const SPEECH_ZCR_MAX: f32 = 0.35;
/// Minimum ratio of 300–3400 Hz speech-band RMS to full-band RMS for speech classification.
const SPEECH_BAND_RATIO_MIN: f32 = 0.45;
/// Minimum signal-to-noise ratio over the adaptive noise floor to classify a frame as speech.
const ADAPTIVE_SNR_MULTIPLIER: f32 = 2.2;
/// Elevated threshold multiplier applied while assistant TTS playback is active (barge-in).
const BARGE_IN_THRESHOLD_MULTIPLIER: f32 = 2.5;
/// Upper cap on the elevated barge-in threshold so strong user speech remains mathematically
/// reachable even at maximum tracked background noise floor.
const BARGE_IN_THRESHOLD_MAX: f32 = 0.45;
/// Exponential moving average smoothing factor for updating the adaptive background noise floor.
const NOISE_FLOOR_EMA_ALPHA: f32 = 0.12;
/// Upper clamp on the adaptive noise floor so sustained loud noise cannot permanently deafen VAD.
const NOISE_FLOOR_MAX: f32 = 0.20;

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

/// Computes the normalized zero-crossing rate (`0.0..=1.0`) of a PCM slice.
pub fn compute_zero_crossing_rate(samples: &[f32]) -> f32 {
    if samples.len() < 2 {
        return 0.0;
    }
    let crossings = samples
        .windows(2)
        .filter(|pair| (pair[0] >= 0.0) != (pair[1] >= 0.0))
        .count();
    crossings as f32 / (samples.len() - 1) as f32
}

/// Computes RMS energy in the 300–3400 Hz human speech band for 16 kHz mono PCM
/// using a lightweight cascaded first-order high-pass + low-pass filter.
pub fn compute_speech_band_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    // 16 kHz first-order filter coefficients: f_hp ≈ 300 Hz, f_lp ≈ 3400 Hz.
    const ALPHA_HP: f64 = 0.8946;
    const ALPHA_LP: f64 = 0.5718;

    let mut prev_x = samples[0] as f64;
    let mut y_hp = 0.0_f64;
    let mut y_lp = 0.0_f64;
    let mut sum_sq = 0.0_f64;

    for &sample in samples {
        let x = sample as f64;
        y_hp = ALPHA_HP * (y_hp + x - prev_x);
        prev_x = x;
        y_lp += ALPHA_LP * (y_hp - y_lp);
        sum_sq += y_lp * y_lp;
    }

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

/// Adaptive speech-band VAD combining an adaptive background noise floor, zero-crossing-rate
/// bounds, and 300–3400 Hz speech-band energy filtering so steady fan or room noise does not
/// trigger false speech starts in continuous full-duplex mode.
#[derive(Debug, Clone)]
pub struct AdaptiveSpeechVad {
    base_threshold: f32,
    silence_hangover_ms: u32,
    noise_floor_rms: f32,
    in_speech: bool,
    silence_since_ms: Option<u64>,
}

impl AdaptiveSpeechVad {
    /// Creates an adaptive speech detector with the given floor threshold and trailing hangover.
    pub fn new(threshold: f32, silence_hangover_ms: u32) -> Self {
        let base_threshold = threshold.max(0.0);
        Self {
            base_threshold,
            silence_hangover_ms,
            noise_floor_rms: (base_threshold * 0.25).min(NOISE_FLOOR_MAX),
            in_speech: false,
            silence_since_ms: None,
        }
    }

    /// Returns the current tracked background noise floor RMS.
    pub fn noise_floor_rms(&self) -> f32 {
        self.noise_floor_rms
    }

    /// Returns the effective speech-band RMS threshold, raised during TTS playback for barge-in
    /// and capped at `0.45` so strong direct speech remains reachable at high noise floors.
    pub fn effective_threshold(&self, assistant_speaking: bool) -> f32 {
        let adaptive = self
            .base_threshold
            .max(self.noise_floor_rms * ADAPTIVE_SNR_MULTIPLIER);
        if assistant_speaking {
            (adaptive * BARGE_IN_THRESHOLD_MULTIPLIER).min(BARGE_IN_THRESHOLD_MAX)
        } else {
            adaptive
        }
    }

    /// Evaluates whether `pcm_16k` represents human speech (or strong barge-in speech while the
    /// assistant is speaking) without mutating utterance hangover state.
    pub fn classify_speech(&self, pcm_16k: &[f32], assistant_speaking: bool) -> (bool, f32, f32) {
        let energy_rms = compute_rms(pcm_16k);
        if energy_rms <= f32::EPSILON {
            return (false, 0.0, 0.0);
        }
        let band_rms = compute_speech_band_rms(pcm_16k);
        let zcr = compute_zero_crossing_rate(pcm_16k);
        let threshold = self.effective_threshold(assistant_speaking);
        let band_ratio = band_rms / energy_rms;
        let zcr_in_speech_range = (SPEECH_ZCR_MIN..=SPEECH_ZCR_MAX).contains(&zcr);
        let is_speech =
            band_rms >= threshold && band_ratio >= SPEECH_BAND_RATIO_MIN && zcr_in_speech_range;
        (is_speech, energy_rms, band_rms)
    }

    /// Returns `true` when user speech exceeds the barge-in threshold (higher while assistant
    /// playback is active to resist speaker bleed/echo).
    pub fn barge_in_detected(&mut self, chunk: &[f32], assistant_speaking: bool) -> bool {
        let (is_speech, _rms, band_rms) = self.classify_speech(chunk, assistant_speaking);
        if !is_speech && !assistant_speaking {
            self.update_noise_floor(band_rms);
        }
        is_speech
    }

    fn update_noise_floor(&mut self, band_rms: f32) {
        let updated =
            self.noise_floor_rms * (1.0 - NOISE_FLOOR_EMA_ALPHA) + band_rms * NOISE_FLOOR_EMA_ALPHA;
        self.noise_floor_rms = updated.clamp(0.0, NOISE_FLOOR_MAX);
    }
}

impl VadDetector for AdaptiveSpeechVad {
    fn process_frame(&mut self, pcm_16k: &[f32], timestamp_ms: u64) -> VadDecision {
        let (is_speech, energy_rms, band_rms) = self.classify_speech(pcm_16k, false);
        if !is_speech {
            self.update_noise_floor(band_rms);
        }

        if !self.in_speech {
            if is_speech {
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
        } else if is_speech {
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
/// and an adaptive noise-floor + ZCR + speech-band energy detector when ONNX runtime
/// weights are not loaded.
#[derive(Debug, Clone)]
pub struct SileroVad {
    adaptive: AdaptiveSpeechVad,
    model_path: Option<PathBuf>,
    onnx_loaded: bool,
}

impl SileroVad {
    /// Attempts to resolve and verify `silero_vad.onnx` via [`ModelDirResolver`].
    ///
    /// Never fails when model weights or an ONNX runtime are absent; in that case
    /// [`Self::is_onnx_loaded`] returns `false` and frames are classified by
    /// [`AdaptiveSpeechVad`].
    pub fn new(threshold: f32, silence_hangover_ms: u32, resolver: &ModelDirResolver) -> Self {
        let adaptive = AdaptiveSpeechVad::new(threshold, silence_hangover_ms);
        let model_path = resolve_and_verify_silero(resolver);
        // ONNX Runtime is optional and not linked in default builds; keep `onnx_loaded = false`
        // until a native ONNX session is actually initialized, while recording verified weights.
        let onnx_loaded = false;

        if let Some(ref path) = model_path {
            tracing::debug!(
                path = %path.display(),
                onnx_loaded,
                "Silero VAD weights verified; using adaptive speech-band detector when ONNX runtime is inactive"
            );
        }

        Self {
            adaptive,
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

    /// Returns the current tracked adaptive background noise floor RMS.
    pub fn noise_floor_rms(&self) -> f32 {
        self.adaptive.noise_floor_rms()
    }

    /// Returns the effective threshold for speech or barge-in detection.
    pub fn effective_threshold(&self, assistant_speaking: bool) -> f32 {
        self.adaptive.effective_threshold(assistant_speaking)
    }

    /// Detects whether `chunk` contains user speech strong enough to barge in over playback.
    ///
    /// Applies a higher speech-band threshold while `assistant_speaking` is `true` so TTS
    /// speaker bleed does not self-interrupt while real user speech cuts playback cleanly.
    pub fn barge_in_detected(&mut self, chunk: &[f32], assistant_speaking: bool) -> bool {
        self.adaptive.barge_in_detected(chunk, assistant_speaking)
    }
}

impl VadDetector for SileroVad {
    fn process_frame(&mut self, pcm_16k: &[f32], timestamp_ms: u64) -> VadDecision {
        self.adaptive.process_frame(pcm_16k, timestamp_ms)
    }

    fn reset(&mut self) {
        self.adaptive.reset();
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

    #[test]
    fn silero_adaptive_vad_rejects_fan_hiss_and_low_hum_while_detecting_speech() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let resolver = ModelDirResolver::new(Some(tmp.path().to_path_buf()));
        let mut vad = SileroVad::new(0.03, 320, &resolver);

        // Low-frequency 60 Hz AC hum (loud amplitude, outside speech band & low ZCR).
        let hum = FakeAudioSource::sine_wave_ms(60.0, 0.20, 160);
        let d_hum = vad.process_frame(&hum, 0);
        assert_eq!(d_hum.state, VadState::Silence);

        // High-frequency fan hiss (6.5 kHz, high ZCR > SPEECH_ZCR_MAX).
        let hiss = FakeAudioSource::sine_wave_ms(6500.0, 0.18, 160);
        for i in 1..=6 {
            let d_hiss = vad.process_frame(&hiss, i * 160);
            assert_eq!(
                d_hiss.state,
                VadState::Silence,
                "fan hiss frame {i} must not false-trigger speech"
            );
        }

        // Real speech-band utterance (440 Hz tone) triggers cleanly over adapted floor.
        let speech = FakeAudioSource::sine_wave_ms(440.0, 0.30, 160);
        let d_speech = vad.process_frame(&speech, 1120);
        assert_eq!(d_speech.state, VadState::Speech);
        assert!(d_speech.speech_started);
    }

    #[test]
    fn silero_vad_barge_in_raises_threshold_while_assistant_is_speaking() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let resolver = ModelDirResolver::new(Some(tmp.path().to_path_buf()));
        let mut vad = SileroVad::new(0.05, 320, &resolver);

        assert!(
            vad.effective_threshold(true) > vad.effective_threshold(false) * 2.0,
            "barge-in threshold while assistant is speaking must be elevated"
        );

        // Moderate speech (band RMS ~0.075): passes normal threshold (0.05) but NOT barge-in (0.125).
        let moderate_bleed = FakeAudioSource::sine_wave_ms(500.0, 0.12, 160);
        assert!(vad.barge_in_detected(&moderate_bleed, false));
        assert!(
            !vad.barge_in_detected(&moderate_bleed, true),
            "moderate TTS bleed must not self-interrupt during assistant playback"
        );

        // Strong direct user speech (band RMS ~0.26): cleanly interrupts playback.
        let loud_user_speech = FakeAudioSource::sine_wave_ms(500.0, 0.42, 160);
        assert!(
            vad.barge_in_detected(&loud_user_speech, true),
            "direct user speech over TTS must trigger barge-in"
        );

        // Even after sustained loud noise pushes noise floor up, barge-in threshold stays <= 0.45.
        let loud_hiss = FakeAudioSource::sine_wave_ms(6500.0, 0.95, 160);
        for i in 0..40 {
            let _ = vad.process_frame(&loud_hiss, i * 160);
        }
        assert!(
            vad.effective_threshold(true) <= 0.45 + f32::EPSILON,
            "barge-in threshold must stay capped at <= 0.45, got {}",
            vad.effective_threshold(true)
        );
        let strong_speech = FakeAudioSource::sine_wave_ms(500.0, 0.85, 160);
        assert!(
            vad.barge_in_detected(&strong_speech, true),
            "strong speech must remain able to barge in even at max noise floor"
        );
    }
}
