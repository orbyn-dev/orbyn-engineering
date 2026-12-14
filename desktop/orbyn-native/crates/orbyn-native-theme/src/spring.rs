//! 120fps damped harmonic oscillator (spring physics) solver for native motion.

use serde::{Deserialize, Serialize};

/// Configuration for a damped spring oscillator.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpringConfig {
    /// Spring stiffness (`k > 0`).
    pub stiffness: f32,
    /// Viscous damping coefficient (`c >= 0`).
    pub damping: f32,
    /// Oscillating mass (`m > 0`).
    pub mass: f32,
    /// Settling epsilon for both displacement and velocity.
    pub precision: f32,
}

impl SpringConfig {
    /// Fast, crisp UI transition (slightly underdamped).
    pub const SNAPPY: Self = Self {
        stiffness: 420.0,
        damping: 32.0,
        mass: 1.0,
        precision: 0.001,
    };

    /// Smooth, critically damped spring with zero overshoot (`c = 2 * sqrt(k * m)`).
    pub const CRITICALLY_DAMPED: Self = Self {
        stiffness: 324.0,
        damping: 36.0,
        mass: 1.0,
        precision: 0.001,
    };

    /// Expressive, bouncy spring for bot micro-interactions.
    pub const PLAYFUL: Self = Self {
        stiffness: 300.0,
        damping: 18.0,
        mass: 1.0,
        precision: 0.001,
    };
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self::SNAPPY
    }
}

/// Mutable state of a single 1D spring.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SpringState {
    pub value: f32,
    pub velocity: f32,
}

impl SpringState {
    /// Maximum sub-step size (`1/120` s) to keep semi-implicit Euler stable even on slow frames.
    const MAX_SUBSTEP_SECS: f32 = 1.0 / 120.0;

    /// Creates a spring resting at `value` with zero velocity.
    pub const fn at(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }

    /// Advances the spring toward `target` by `dt_secs`.
    ///
    /// Returns `true` if the spring is still in motion, or `false` once it has settled at `target`.
    /// When `reduce_motion` is `true`, the spring snaps immediately to `target` with zero velocity.
    pub fn step(
        &mut self,
        target: f32,
        dt_secs: f32,
        config: SpringConfig,
        reduce_motion: bool,
    ) -> bool {
        if !target.is_finite() {
            return false;
        }
        if reduce_motion {
            self.value = target;
            self.velocity = 0.0;
            return false;
        }
        if !dt_secs.is_finite()
            || dt_secs <= 0.0
            || !config.mass.is_finite()
            || config.mass <= 0.0
            || !config.stiffness.is_finite()
            || !config.damping.is_finite()
        {
            return false;
        }

        // Clamp huge frame spikes (e.g. window wake) to 100ms, then sub-step at <= 1/120s.
        let mut remaining = dt_secs.min(0.1);
        let precision = config.precision.max(1e-6);

        while remaining > 0.0 {
            let h = remaining.min(Self::MAX_SUBSTEP_SECS);
            remaining -= h;

            let displacement = self.value - target;
            let spring_force = -config.stiffness * displacement;
            let damping_force = -config.damping * self.velocity;
            let acceleration = (spring_force + damping_force) / config.mass;

            self.velocity += acceleration * h;
            self.value += self.velocity * h;
        }

        if (self.value - target).abs() <= precision && self.velocity.abs() <= precision {
            self.value = target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT_120FPS: f32 = 1.0 / 120.0;

    #[test]
    fn reduce_motion_snaps_immediately_to_target() {
        let mut spring = SpringState::at(0.0);
        let animating = spring.step(1.0, DT_120FPS, SpringConfig::PLAYFUL, true);
        assert!(!animating);
        assert_eq!(spring.value, 1.0);
        assert_eq!(spring.velocity, 0.0);
    }

    #[test]
    fn snappy_spring_converges_smoothly_at_120fps() {
        let mut spring = SpringState::at(0.0);
        let mut steps = 0;
        while spring.step(1.0, DT_120FPS, SpringConfig::SNAPPY, false) && steps < 600 {
            steps += 1;
        }
        assert!(
            steps > 10 && steps < 300,
            "expected convergence in 10..300 frames at 120fps, took {steps}"
        );
        assert_eq!(spring.value, 1.0);
        assert_eq!(spring.velocity, 0.0);
    }

    #[test]
    fn critically_damped_spring_does_not_overshoot() {
        let mut spring = SpringState::at(0.0);
        let mut max_value = 0.0_f32;
        for _ in 0..600 {
            let active = spring.step(1.0, DT_120FPS, SpringConfig::CRITICALLY_DAMPED, false);
            max_value = max_value.max(spring.value);
            if !active {
                break;
            }
        }
        assert!(
            max_value <= 1.001,
            "critically damped spring overshot target: {max_value}"
        );
        assert_eq!(spring.value, 1.0);
    }

    #[test]
    fn underdamped_playful_spring_overshoots_then_settles() {
        let mut spring = SpringState::at(0.0);
        let mut max_value = 0.0_f32;
        let mut settled = false;
        for _ in 0..600 {
            let active = spring.step(1.0, DT_120FPS, SpringConfig::PLAYFUL, false);
            max_value = max_value.max(spring.value);
            if !active {
                settled = true;
                break;
            }
        }
        assert!(
            max_value > 1.05,
            "expected underdamped overshoot > 1.05, got {max_value}"
        );
        assert!(settled, "playful spring must settle within 5 seconds");
        assert_eq!(spring.value, 1.0);
    }

    #[test]
    fn zero_dt_and_non_finite_inputs_do_not_teleport_or_corrupt_state() {
        let mut spring = SpringState::at(0.25);
        assert!(!spring.step(1.0, 0.0, SpringConfig::SNAPPY, false));
        assert_eq!(spring.value, 0.25);
        assert_eq!(spring.velocity, 0.0);

        let bad_mass = SpringConfig {
            mass: f32::NAN,
            ..SpringConfig::SNAPPY
        };
        assert!(!spring.step(1.0, DT_120FPS, bad_mass, false));
        assert_eq!(spring.value, 0.25);

        assert!(!spring.step(f32::NAN, DT_120FPS, SpringConfig::SNAPPY, true));
        assert_eq!(spring.value, 0.25);
    }
}
