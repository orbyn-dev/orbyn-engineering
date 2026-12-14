//! 120fps damped harmonic oscillator, reduced-motion linear fade, and deterministic
//! bot-face motion evaluator for Orbyn Native GPUI surfaces.

use std::f32::consts::TAU;

use crate::bot_face::BotExpression;

/// Maximum semi-implicit Euler sub-step (`1/120` s) for frame-rate-independent stability.
pub const MAX_SUBSTEP_SECS: f32 = 1.0 / 120.0;

/// Maximum clamped frame delta (`100ms`) so window wake spikes never destabilize springs.
const MAX_FRAME_DT_SECS: f32 = 0.1;

/// Canonical Orbyn motion presets tuned for 120fps native interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SpringPreset {
    #[default]
    Snappy,
    Drawer,
    Handoff,
}

impl SpringPreset {
    /// All canonical spring presets.
    pub const ALL: [Self; 3] = [Self::Snappy, Self::Drawer, Self::Handoff];

    /// Resolves the physical spring constants for this preset.
    pub const fn dynamics(self) -> SpringDynamics {
        match self {
            Self::Snappy => SpringDynamics::SNAPPY,
            Self::Drawer => SpringDynamics::DRAWER,
            Self::Handoff => SpringDynamics::HANDOFF,
        }
    }
}

/// Physical parameters of a damped harmonic oscillator (named to avoid colliding with `gpui::SpringConfig`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringDynamics {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
    pub precision: f32,
}

impl SpringDynamics {
    /// Fast, crisp UI micro-interactions.
    pub const SNAPPY: Self = Self::new(480.0, 34.0, 1.0);
    /// Smooth drawer and panel transitions.
    pub const DRAWER: Self = Self::new(360.0, 32.0, 1.0);
    /// Expressive agent handoff and presence transitions.
    pub const HANDOFF: Self = Self::new(280.0, 24.0, 1.0);

    pub const fn new(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self {
            stiffness,
            damping,
            mass,
            precision: 0.001,
        }
    }

    fn is_valid(self) -> bool {
        self.mass.is_finite()
            && self.mass > 0.0
            && self.stiffness.is_finite()
            && self.stiffness > 0.0
            && self.damping.is_finite()
            && self.damping >= 0.0
    }
}

impl Default for SpringDynamics {
    fn default() -> Self {
        Self::SNAPPY
    }
}

/// Mutable 1D spring track driven at up to 120fps via sub-stepped semi-implicit Euler integration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringTrack {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub dynamics: SpringDynamics,
}

impl SpringTrack {
    /// Creates a settled track resting at `initial` using `preset`.
    pub const fn new(initial: f32, preset: SpringPreset) -> Self {
        Self::with_dynamics(initial, preset.dynamics())
    }

    /// Creates a settled track resting at `initial` using custom `dynamics`.
    pub const fn with_dynamics(initial: f32, dynamics: SpringDynamics) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            dynamics,
        }
    }

    /// Updates the spring target; ignores non-finite values.
    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Immediately settles the track at `value` with zero velocity.
    pub fn snap(&mut self, value: f32) {
        if value.is_finite() {
            self.value = value;
            self.target = value;
            self.velocity = 0.0;
        }
    }

    /// Returns `true` when displacement and velocity are both within settling precision.
    pub fn is_settled(&self) -> bool {
        let eps = self.dynamics.precision.max(1e-6);
        (self.value - self.target).abs() <= eps && self.velocity.abs() <= eps
    }

    /// Advances the spring by `dt_secs`, sub-stepping at `<= 1/120` s.
    ///
    /// Returns `true` if still animating, or `false` once settled. When `reduce_motion` is `true`,
    /// the track snaps immediately to `target` with zero velocity.
    pub fn step(&mut self, dt_secs: f32, reduce_motion: bool) -> bool {
        if !self.target.is_finite() {
            return false;
        }
        if reduce_motion {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        if !dt_secs.is_finite() || dt_secs <= 0.0 || !self.dynamics.is_valid() {
            return false;
        }

        let mut remaining = dt_secs.min(MAX_FRAME_DT_SECS);
        while remaining > 0.0 {
            let h = remaining.min(MAX_SUBSTEP_SECS);
            remaining -= h;

            let displacement = self.value - self.target;
            let accel = (-self.dynamics.stiffness * displacement
                - self.dynamics.damping * self.velocity)
                / self.dynamics.mass;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }

        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

/// Reduced-motion 120ms linear opacity fade with strictly zero spatial translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReduceMotionFade {
    pub opacity: f32,
    pub target: f32,
    pub translate_x: f32,
    pub translate_y: f32,
}

impl ReduceMotionFade {
    /// Canonical reduced-motion fade duration (`120ms`).
    pub const DURATION_SECS: f32 = 0.12;
    /// Canonical reduced-motion fade duration in milliseconds.
    pub const DURATION_MS: u64 = 120;

    /// Creates a fade resting at `initial_opacity` clamped to `0.0..=1.0`.
    pub fn new(initial_opacity: f32) -> Self {
        let clamped = sanitize_unit(initial_opacity);
        Self {
            opacity: clamped,
            target: clamped,
            translate_x: 0.0,
            translate_y: 0.0,
        }
    }

    /// Sets the target opacity clamped to `0.0..=1.0`.
    pub fn set_target(&mut self, target: f32) {
        self.target = sanitize_unit(target);
    }

    /// Returns `true` when opacity has reached `target`.
    pub fn is_settled(&self) -> bool {
        (self.opacity - self.target).abs() <= 1e-5
    }

    /// Advances linear opacity at `1.0 / 0.12s` while guaranteeing `translate_x == 0.0` and `translate_y == 0.0`.
    pub fn step(&mut self, dt_secs: f32) -> bool {
        self.translate_x = 0.0;
        self.translate_y = 0.0;
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return !self.is_settled();
        }
        let max_delta = dt_secs / Self::DURATION_SECS;
        let diff = self.target - self.opacity;
        if diff.abs() <= max_delta {
            self.opacity = self.target;
            false
        } else {
            self.opacity = (self.opacity + diff.signum() * max_delta).clamp(0.0, 1.0);
            true
        }
    }

    /// Samples a deterministic 120ms linear opacity interpolation from `from` to `to`.
    pub fn sample(elapsed_secs: f32, from: f32, to: f32) -> f32 {
        let t = if elapsed_secs.is_finite() {
            (elapsed_secs / Self::DURATION_SECS).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let (a, b) = (sanitize_unit(from), sanitize_unit(to));
        (a + (b - a) * t).clamp(0.0, 1.0)
    }
}

/// Deterministic per-frame transform and facial parameters for [`crate::bot_face::BotFace`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotFaceFrame {
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale: f32,
    pub opacity: f32,
    pub eye_offset_x: f32,
    pub eye_offset_y: f32,
    pub eye_scale_y: f32,
    pub ring_opacity: f32,
}

impl Default for BotFaceFrame {
    fn default() -> Self {
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            scale: 1.0,
            opacity: 1.0,
            eye_offset_x: 0.0,
            eye_offset_y: 0.0,
            eye_scale_y: 1.0,
            ring_opacity: 0.25,
        }
    }
}

/// Evaluates a deterministic animation frame for `expression` at `elapsed_ms`.
///
/// When `reduce_motion` is `true`, spatial translation is strictly `0.0` (`translate_x == 0.0`,
/// `translate_y == 0.0`) and transitions use only gentle 120ms linear opacity fades.
pub fn evaluate_bot_face_frame(
    expression: BotExpression,
    elapsed_ms: u64,
    reduce_motion: bool,
) -> BotFaceFrame {
    if reduce_motion {
        let fade_in = ReduceMotionFade::sample(elapsed_ms as f32 / 1000.0, 0.88, 1.0);
        let ring_opacity = match expression {
            BotExpression::Idle => 0.22,
            BotExpression::Thinking => 0.42,
            BotExpression::Coding => 0.52,
            BotExpression::Reviewing => 0.46,
            BotExpression::Waiting => 0.58,
            BotExpression::Done => 0.62,
            BotExpression::Failed => 0.68,
        };
        let eye_scale_y = match expression {
            BotExpression::Done => 0.78,
            BotExpression::Failed => 0.62,
            _ => 1.0,
        };
        return BotFaceFrame {
            opacity: fade_in,
            eye_scale_y,
            ring_opacity,
            ..BotFaceFrame::default()
        };
    }

    let cycle = expression.cycle_ms().max(1);
    let phase = (elapsed_ms % cycle) as f32 / cycle as f32;
    let angle = phase * TAU;
    let wave = 0.5 + 0.5 * angle.sin();
    let fast_wave = 0.5 + 0.5 * (angle * 2.0).sin();

    match expression {
        BotExpression::Idle => {
            let blink = if phase > 0.92 {
                1.0 - 0.82 * ((phase - 0.92) / 0.08 * std::f32::consts::PI).sin()
            } else {
                1.0
            };
            BotFaceFrame {
                translate_y: 0.4 * angle.sin(),
                eye_scale_y: blink.clamp(0.15, 1.0),
                ring_opacity: 0.20 + 0.08 * wave,
                ..BotFaceFrame::default()
            }
        }
        BotExpression::Thinking => BotFaceFrame {
            translate_y: -0.7 * angle.sin(),
            scale: 1.0 + 0.02 * (angle * 2.0).sin(),
            eye_offset_x: 1.1 * angle.sin(),
            eye_offset_y: -0.7,
            eye_scale_y: 0.95,
            ring_opacity: 0.28 + 0.36 * wave,
            ..BotFaceFrame::default()
        },
        BotExpression::Coding => BotFaceFrame {
            translate_y: -0.65 * (angle * 2.0).sin().abs(),
            scale: 1.0 + 0.025 * (angle * 2.0).cos(),
            eye_offset_x: 1.3 * (angle * 2.0).sin(),
            eye_offset_y: 0.35,
            eye_scale_y: 0.9,
            ring_opacity: 0.36 + 0.38 * fast_wave,
            ..BotFaceFrame::default()
        },
        BotExpression::Reviewing => BotFaceFrame {
            translate_y: 0.25 * (angle * 2.0).sin(),
            eye_offset_x: 1.5 * angle.sin(),
            eye_scale_y: 0.88,
            ring_opacity: 0.32 + 0.28 * (0.5 + 0.5 * angle.cos()),
            ..BotFaceFrame::default()
        },
        BotExpression::Waiting => BotFaceFrame {
            translate_y: -wave,
            scale: 1.0 + 0.03 * wave,
            eye_offset_y: -0.25,
            eye_scale_y: 1.05,
            ring_opacity: 0.32 + 0.52 * wave,
            ..BotFaceFrame::default()
        },
        BotExpression::Done => BotFaceFrame {
            translate_y: -0.45 * wave,
            scale: 1.0 + 0.04 * wave,
            eye_offset_y: -0.15,
            eye_scale_y: 0.72,
            ring_opacity: 0.48 + 0.20 * wave,
            ..BotFaceFrame::default()
        },
        BotExpression::Failed => BotFaceFrame {
            translate_x: 1.6 * (1.0 - phase).max(0.0) * (angle * 3.0).sin(),
            eye_offset_y: 0.2,
            eye_scale_y: 0.55,
            ring_opacity: 0.46 + 0.38 * fast_wave,
            ..BotFaceFrame::default()
        },
    }
}

fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT_120FPS: f32 = 1.0 / 120.0;

    #[test]
    fn all_three_spring_presets_converge_smoothly_at_120fps() {
        for preset in SpringPreset::ALL {
            let mut track = SpringTrack::new(0.0, preset);
            track.set_target(1.0);
            assert!(!track.is_settled());

            let mut frames = 0;
            while track.step(DT_120FPS, false) && frames < 600 {
                frames += 1;
            }
            assert!(
                frames > 10 && frames < 360,
                "preset {preset:?} converged in unexpected frame count: {frames}"
            );
            assert!(track.is_settled());
            assert_eq!(track.value, 1.0);
            assert_eq!(track.velocity, 0.0);
        }
    }

    #[test]
    fn spring_substeps_large_frame_deltas_and_snaps_in_reduce_motion() {
        let mut track = SpringTrack::new(0.0, SpringPreset::Handoff);
        track.set_target(1.0);
        for _ in 0..40 {
            track.step(1.0 / 20.0, false);
        }
        assert!(track.is_settled() && track.value == 1.0);

        let mut reduced = SpringTrack::new(0.0, SpringPreset::Snappy);
        reduced.set_target(42.0);
        assert!(!reduced.step(DT_120FPS, true));
        assert_eq!((reduced.value, reduced.velocity), (42.0, 0.0));

        let mut bad = SpringTrack::with_dynamics(0.5, SpringDynamics::new(-10.0, 5.0, 1.0));
        bad.set_target(1.0);
        assert!(!bad.step(DT_120FPS, false));
        assert_eq!(bad.value, 0.5);

        let mut neg_damp = SpringTrack::with_dynamics(0.5, SpringDynamics::new(100.0, -1.0, 1.0));
        neg_damp.set_target(1.0);
        assert!(!neg_damp.step(DT_120FPS, false));
        assert_eq!(neg_damp.value, 0.5);
    }

    #[test]
    fn reduce_motion_fade_completes_linearly_in_120ms_with_zero_translation() {
        let mut fade = ReduceMotionFade::new(0.0);
        fade.set_target(1.0);
        assert!(fade.step(0.06));
        assert!((fade.opacity - 0.5).abs() < 1e-4);
        assert_eq!((fade.translate_x, fade.translate_y), (0.0, 0.0));

        assert!(!fade.step(0.06));
        assert_eq!(fade.opacity, 1.0);
        assert_eq!((fade.translate_x, fade.translate_y), (0.0, 0.0));
        assert!(fade.is_settled());

        assert!((ReduceMotionFade::sample(0.06, 0.0, 1.0) - 0.5).abs() < 1e-4);
        assert_eq!(ReduceMotionFade::sample(0.12, 0.0, 1.0), 1.0);
    }

    #[test]
    fn bot_face_frames_are_deterministic_bounded_and_zero_translation_in_reduce_motion() {
        for expr in BotExpression::ALL {
            for &ms in &[0_u64, 60, 120, 450, 1100, 2950] {
                let full = evaluate_bot_face_frame(expr, ms, false);
                assert_eq!(full, evaluate_bot_face_frame(expr, ms, false));
                assert!(full.translate_x.abs() <= 2.0 && full.translate_y.abs() <= 2.0);
                assert!((0.85..=1.15).contains(&full.scale));
                assert!((0.0..=1.0).contains(&full.opacity));
                assert!((0.1..=1.2).contains(&full.eye_scale_y));
                assert!((0.0..=1.0).contains(&full.ring_opacity));

                let reduced = evaluate_bot_face_frame(expr, ms, true);
                assert_eq!((reduced.translate_x, reduced.translate_y), (0.0, 0.0));
                assert_eq!((reduced.eye_offset_x, reduced.eye_offset_y), (0.0, 0.0));
                assert_eq!(reduced.scale, 1.0);
                assert!((0.0..=1.0).contains(&reduced.opacity));
                assert!((0.0..=1.0).contains(&reduced.ring_opacity));
            }
        }
    }
}
