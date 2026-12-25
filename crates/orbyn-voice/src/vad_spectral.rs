//! Spectral flatness, `400..=900 ms` turn-end silence clamping, hardware AEC mode, and VAD backend kind.

use std::f64::consts::TAU;
use std::fmt;

use crate::types::TARGET_SAMPLE_RATE_HZ;

pub const TURN_END_SILENCE_MIN_MS: u32 = 400;
pub const TURN_END_SILENCE_MAX_MS: u32 = 900;
pub const TURN_END_SILENCE_DEFAULT_MS: u32 = 640;
pub(crate) const SPEECH_SPECTRAL_FLATNESS_MAX: f32 = 0.72;
const PROBE_FREQS_HZ: [f64; 8] = [300.0, 440.0, 660.0, 960.0, 1400.0, 2000.0, 2800.0, 3600.0];

pub fn clamp_turn_end_silence_ms(ms: u32) -> u32 {
    ms.clamp(TURN_END_SILENCE_MIN_MS, TURN_END_SILENCE_MAX_MS)
}

/// Active VAD implementation backend reported honestly to callers and diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VadBackendKind {
    AdaptiveSpectral,
    SileroOnnx,
}

impl fmt::Display for VadBackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AdaptiveSpectral => f.write_str("adaptive_spectral"),
            Self::SileroOnnx => f.write_str("silero_onnx"),
        }
    }
}

/// Acoustic echo cancellation mode active on the microphone input stream.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AecMode {
    HardwareVoiceProcessing,
    #[default]
    SoftwareAdaptive,
}

/// Computes RMS energy in the 300–3400 Hz human speech band at 16 kHz.
pub fn compute_speech_band_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    const ALPHA_HP: f64 = 0.8946;
    const ALPHA_LP: f64 = 0.5718;
    let mut prev_x = samples[0] as f64;
    let (mut y_hp, mut y_lp, mut sum_sq) = (0.0_f64, 0.0_f64, 0.0_f64);
    for &sample in samples {
        let x = sample as f64;
        y_hp = ALPHA_HP * (y_hp + x - prev_x);
        prev_x = x;
        y_lp += ALPHA_LP * (y_hp - y_lp);
        sum_sq += y_lp * y_lp;
    }
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

/// Computes spectral flatness (`0.0..=1.0`) across 8 log-spaced speech sub-bands at 16 kHz.
pub fn compute_spectral_flatness(samples: &[f32]) -> f32 {
    if samples.len() < 16 {
        return 0.0;
    }
    let sr = TARGET_SAMPLE_RATE_HZ as f64;
    let inv_n = 1.0 / (samples.len() as f64);
    let (mut sum_p, mut sum_log) = (0.0_f64, 0.0_f64);
    const EPS: f64 = 1e-12;
    for &freq in &PROBE_FREQS_HZ {
        let coeff = 2.0 * (TAU * freq / sr).cos();
        let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
        for &sample in samples {
            let s = (sample as f64) + coeff * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        let p = ((s1 * s1 + s2 * s2 - coeff * s1 * s2) * inv_n * inv_n).max(0.0) + EPS;
        sum_p += p;
        sum_log += p.ln();
    }
    let bins = PROBE_FREQS_HZ.len() as f64;
    let arith = sum_p / bins;
    if arith <= EPS * 2.0 {
        return 0.0;
    }
    ((sum_log / bins).exp() / arith).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::FakeAudioSource;
    use crate::types::VoiceConfig;
    use crate::vad::{SileroVad, VadDetector};

    #[test]
    fn spectral_flatness_and_turn_end_silence_with_hardware_aec() {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let white: Vec<f32> = (0..2_560)
            .map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((((seed >> 33) as f32) / (u32::MAX as f32)) * 2.0 - 1.0) * 0.25
            })
            .collect();
        assert!(compute_spectral_flatness(&white) > 0.65);
        assert!(compute_spectral_flatness(&FakeAudioSource::sine_wave_ms(440.0, 0.25, 160)) < 0.20);

        assert_eq!(clamp_turn_end_silence_ms(120), 400);
        assert_eq!(clamp_turn_end_silence_ms(1_500), 900);
        let cfg = VoiceConfig {
            silence_hangover_ms: 200,
            ..VoiceConfig::default()
        };
        let mut vad = SileroVad::from_config(&cfg);
        assert_eq!(vad.active_backend(), VadBackendKind::AdaptiveSpectral);
        assert_eq!(vad.turn_end_silence_ms(), 400);

        let speech = FakeAudioSource::sine_wave_ms(440.0, 0.25, 100);
        let silence = FakeAudioSource::silence_ms(100);
        assert!(vad.process_frame(&speech, 0).speech_started);
        assert!(!vad.process_frame(&silence, 100).speech_ended);
        assert!(!vad.process_frame(&silence, 400).speech_ended);
        assert!(vad.process_frame(&silence, 500).speech_ended);

        let normal = vad.effective_threshold_with_aec(false, AecMode::HardwareVoiceProcessing);
        assert!(
            (vad.effective_threshold_with_aec(true, AecMode::HardwareVoiceProcessing) - normal)
                .abs()
                < f32::EPSILON
        );
        assert!(vad.effective_threshold_with_aec(true, AecMode::SoftwareAdaptive) > normal * 2.0);
    }
}
