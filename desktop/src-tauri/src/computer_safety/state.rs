//! Pure Rust state machine for `PhysicalInputMonitor`.
//!
//! Tracks Computer Use execution state, synthetic event suppression (so agent-generated
//! pointer moves and key presses are never mistaken for human takeover), pointer-move
//! auto-pause (`> 16.0px` Euclidean distance), single `Esc` interrupt, double `Esc`
//! panic-stop within `1000ms`, and optional external key takeover.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Physical pointer movement exceeding this Euclidean distance (in logical pixels) pauses execution.
pub const POINTER_TAKEOVER_THRESHOLD_PX: f64 = 16.0;

/// Maximum interval between two `Esc` presses to trigger a full panic-stop abort.
pub const DOUBLE_ESC_WINDOW_MS: u64 = 1_000;

/// User-facing status message emitted when human takeover pauses Computer Use.
pub const PAUSED_BY_HUMAN_MESSAGE: &str = "Paused — you took control";

/// Window during which a recorded synthetic event matches an incoming OS hook event.
pub const SYNTHETIC_SUPPRESSION_WINDOW_MS: u64 = 250;

/// Tolerance in logical pixels when matching a synthetic pointer move against OS coordinates.
const SYNTHETIC_POINTER_TOLERANCE_PX: f64 = 2.0;

/// Maximum queued synthetic records to keep memory strictly bounded.
#[allow(dead_code)] // Used by synthetic suppression registration methods below.
const MAX_SYNTHETIC_QUEUE: usize = 64;

/// Execution lifecycle phase observed by `PhysicalInputMonitor`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionPhase {
    #[default]
    Idle,
    Running,
    PausedByHuman,
    Aborted,
}

/// High-level safety event emitted when physical human input intervenes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SafetyEvent {
    PausedByHuman { message: String },
    Interrupted,
    Aborted,
}

/// Logical desktop pointer position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PointerPos {
    pub x: f64,
    pub y: f64,
}

impl PointerPos {
    pub fn is_valid(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    pub fn distance_to(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

fn default_true() -> bool {
    true
}

/// Serializable status returned by `computer_safety_status` and lifecycle commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetyStatus {
    pub phase: ExecutionPhase,
    pub hooks_active: bool,
    pub held_key_count: usize,
    #[serde(default = "default_true")]
    pub pointer_pause: bool,
    #[serde(default = "default_true")]
    pub double_esc_abort: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
}

/// Pure Rust state machine driving physical input takeover detection and panic-stop.
#[derive(Debug, Clone)]
pub struct PhysicalInputMonitorState {
    phase: ExecutionPhase,
    anchor: Option<PointerPos>,
    last_esc_ms: Option<u64>,
    pointer_pause: bool,
    double_esc_abort: bool,
    pause_on_external_key: bool,
    synthetic_pointers: VecDeque<(PointerPos, u64)>,
    synthetic_keys: VecDeque<(u16, u64)>,
    last_message: Option<String>,
}

impl Default for PhysicalInputMonitorState {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicalInputMonitorState {
    pub fn new() -> Self {
        Self {
            phase: ExecutionPhase::Idle,
            anchor: None,
            last_esc_ms: None,
            pointer_pause: true,
            double_esc_abort: true,
            pause_on_external_key: true,
            synthetic_pointers: VecDeque::new(),
            synthetic_keys: VecDeque::new(),
            last_message: None,
        }
    }

    pub fn phase(&self) -> ExecutionPhase {
        self.phase
    }

    pub fn last_message(&self) -> Option<&str> {
        self.last_message.as_deref()
    }

    pub fn pointer_pause(&self) -> bool {
        self.pointer_pause
    }

    pub fn double_esc_abort(&self) -> bool {
        self.double_esc_abort
    }

    pub fn set_pointer_pause(&mut self, enabled: bool) {
        self.pointer_pause = enabled;
    }

    pub fn set_double_esc_abort(&mut self, enabled: bool) {
        self.double_esc_abort = enabled;
        if !enabled {
            self.last_esc_ms = None;
        }
    }

    #[allow(dead_code)] // Integration API configured by the Computer Use driver.
    pub fn set_pause_on_external_key(&mut self, enabled: bool) {
        self.pause_on_external_key = enabled;
    }

    /// Transitions into `Running` with an optional starting pointer anchor.
    pub fn start(&mut self, initial_anchor: Option<PointerPos>) {
        self.phase = ExecutionPhase::Running;
        self.anchor = initial_anchor.filter(PointerPos::is_valid);
        self.last_esc_ms = None;
        self.synthetic_pointers.clear();
        self.synthetic_keys.clear();
        self.last_message = None;
    }

    /// Transitions cleanly back to `Idle` and clears transient tracking state.
    pub fn stop(&mut self) {
        self.phase = ExecutionPhase::Idle;
        self.anchor = None;
        self.last_esc_ms = None;
        self.synthetic_pointers.clear();
        self.synthetic_keys.clear();
        self.last_message = None;
    }

    /// Immediately transitions to `Aborted` (used by explicit panic-stop command).
    pub fn force_abort(&mut self) -> SafetyEvent {
        self.phase = ExecutionPhase::Aborted;
        self.last_esc_ms = None;
        self.synthetic_pointers.clear();
        self.synthetic_keys.clear();
        self.last_message = Some("Aborted".to_owned());
        SafetyEvent::Aborted
    }

    /// Records a synthetic pointer move generated by Computer Use so the matching OS hook
    /// event is suppressed and advances the anchor instead of pausing execution.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn record_synthetic_pointer(&mut self, pos: PointerPos, at_ms: u64) {
        if !pos.is_valid() {
            return;
        }
        self.prune_synthetic(at_ms);
        if self.synthetic_pointers.len() >= MAX_SYNTHETIC_QUEUE {
            self.synthetic_pointers.pop_front();
        }
        self.synthetic_pointers.push_back((pos, at_ms));
        self.anchor = Some(pos);
    }

    /// Advances the pointer anchor to a tagged synthetic cursor position so the takeover
    /// threshold (`> 16.0px`) tracks where the agent moved the cursor across processes.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn advance_anchor(&mut self, pos: PointerPos) {
        if self.phase == ExecutionPhase::Running && pos.is_valid() {
            self.anchor = Some(pos);
        }
    }

    /// Records a synthetic key press generated by Computer Use so the matching OS hook
    /// event is suppressed instead of pausing execution.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn record_synthetic_key(&mut self, key_code: u16, at_ms: u64) {
        self.prune_synthetic(at_ms);
        if self.synthetic_keys.len() >= MAX_SYNTHETIC_QUEUE {
            self.synthetic_keys.pop_front();
        }
        self.synthetic_keys.push_back((key_code, at_ms));
    }

    /// Feeds a pointer movement sample at monotonic timestamp `at_ms`.
    pub fn on_pointer_move(&mut self, pos: PointerPos, at_ms: u64) -> Option<SafetyEvent> {
        if self.phase != ExecutionPhase::Running || !pos.is_valid() {
            return None;
        }
        self.prune_synthetic(at_ms);
        if let Some(index) = self
            .synthetic_pointers
            .iter()
            .position(|(target, _)| target.distance_to(pos) <= SYNTHETIC_POINTER_TOLERANCE_PX)
        {
            self.synthetic_pointers.remove(index);
            self.anchor = Some(pos);
            return None;
        }
        if !self.pointer_pause {
            self.anchor = Some(pos);
            return None;
        }
        let Some(anchor) = self.anchor else {
            self.anchor = Some(pos);
            return None;
        };
        if anchor.distance_to(pos) > POINTER_TAKEOVER_THRESHOLD_PX {
            self.phase = ExecutionPhase::PausedByHuman;
            self.last_message = Some(PAUSED_BY_HUMAN_MESSAGE.to_owned());
            return Some(SafetyEvent::PausedByHuman {
                message: PAUSED_BY_HUMAN_MESSAGE.to_owned(),
            });
        }
        None
    }

    /// Feeds a physical `Esc` press at monotonic timestamp `at_ms`.
    pub fn on_escape_press(&mut self, at_ms: u64) -> Option<SafetyEvent> {
        if !matches!(
            self.phase,
            ExecutionPhase::Running | ExecutionPhase::PausedByHuman
        ) {
            return None;
        }
        if self.double_esc_abort {
            if let Some(prev) = self.last_esc_ms
                && at_ms.saturating_sub(prev) <= DOUBLE_ESC_WINDOW_MS
            {
                self.phase = ExecutionPhase::Aborted;
                self.last_esc_ms = None;
                self.last_message = Some("Aborted".to_owned());
                return Some(SafetyEvent::Aborted);
            }
            self.last_esc_ms = Some(at_ms);
        } else {
            self.last_esc_ms = None;
        }
        Some(SafetyEvent::Interrupted)
    }

    /// Feeds a physical key press at monotonic timestamp `at_ms`.
    pub fn on_key_press(
        &mut self,
        key_code: u16,
        is_escape: bool,
        at_ms: u64,
    ) -> Option<SafetyEvent> {
        if is_escape {
            return self.on_escape_press(at_ms);
        }
        if self.phase != ExecutionPhase::Running {
            return None;
        }
        self.prune_synthetic(at_ms);
        if let Some(index) = self
            .synthetic_keys
            .iter()
            .position(|(code, _)| *code == key_code)
        {
            self.synthetic_keys.remove(index);
            return None;
        }
        if self.pause_on_external_key {
            self.phase = ExecutionPhase::PausedByHuman;
            self.last_message = Some(PAUSED_BY_HUMAN_MESSAGE.to_owned());
            return Some(SafetyEvent::PausedByHuman {
                message: PAUSED_BY_HUMAN_MESSAGE.to_owned(),
            });
        }
        None
    }

    fn prune_synthetic(&mut self, now_ms: u64) {
        while let Some(&(_, ts)) = self.synthetic_pointers.front() {
            if now_ms.saturating_sub(ts) > SYNTHETIC_SUPPRESSION_WINDOW_MS {
                self.synthetic_pointers.pop_front();
            } else {
                break;
            }
        }
        while let Some(&(_, ts)) = self.synthetic_keys.front() {
            if now_ms.saturating_sub(ts) > SYNTHETIC_SUPPRESSION_WINDOW_MS {
                self.synthetic_keys.pop_front();
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_state_ignores_pointer_and_key_events() {
        let mut state = PhysicalInputMonitorState::new();
        assert_eq!(state.phase(), ExecutionPhase::Idle);
        assert_eq!(
            state.on_pointer_move(PointerPos { x: 500.0, y: 500.0 }, 10),
            None
        );
        assert_eq!(state.on_key_press(53, true, 20), None);
        assert_eq!(state.on_key_press(12, false, 30), None);
        assert_eq!(state.phase(), ExecutionPhase::Idle);
    }

    #[test]
    fn pointer_movement_over_16px_pauses_with_takeover_message() {
        let mut state = PhysicalInputMonitorState::new();
        state.start(Some(PointerPos { x: 100.0, y: 100.0 }));

        // Exact 16.0px threshold does NOT pause.
        assert_eq!(
            state.on_pointer_move(PointerPos { x: 116.0, y: 100.0 }, 50),
            None
        );
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Diagonal (12, 12) => hypot = 16.97px > 16.0px => pauses.
        let event = state.on_pointer_move(PointerPos { x: 112.0, y: 112.0 }, 60);
        assert_eq!(
            event,
            Some(SafetyEvent::PausedByHuman {
                message: PAUSED_BY_HUMAN_MESSAGE.to_owned(),
            })
        );
        assert_eq!(state.phase(), ExecutionPhase::PausedByHuman);
        assert_eq!(state.last_message(), Some(PAUSED_BY_HUMAN_MESSAGE));
    }

    #[test]
    fn synthetic_pointer_moves_are_suppressed_and_advance_anchor() {
        let mut state = PhysicalInputMonitorState::new();
        state.start(Some(PointerPos { x: 10.0, y: 10.0 }));

        // Agent moves pointer 300px away.
        state.record_synthetic_pointer(PointerPos { x: 310.0, y: 10.0 }, 100);
        assert_eq!(
            state.on_pointer_move(PointerPos { x: 310.5, y: 10.0 }, 120),
            None
        );
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Small jitter around the new anchor does not pause.
        assert_eq!(
            state.on_pointer_move(PointerPos { x: 315.0, y: 12.0 }, 130),
            None
        );
        // Physical move > 16px from the new anchor DOES pause.
        assert!(matches!(
            state.on_pointer_move(PointerPos { x: 340.0, y: 10.0 }, 140),
            Some(SafetyEvent::PausedByHuman { .. })
        ));
    }

    #[test]
    fn single_esc_interrupts_and_double_esc_within_1000ms_aborts() {
        let mut state = PhysicalInputMonitorState::new();
        state.start(None);

        assert_eq!(
            state.on_key_press(53, true, 1_000),
            Some(SafetyEvent::Interrupted)
        );
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Outside 1000ms window => treated as a fresh single Esc interrupt.
        assert_eq!(
            state.on_key_press(53, true, 2_001),
            Some(SafetyEvent::Interrupted)
        );
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Within 1000ms (exact boundary 1000ms) => Aborted!
        assert_eq!(
            state.on_key_press(53, true, 3_001),
            Some(SafetyEvent::Aborted)
        );
        assert_eq!(state.phase(), ExecutionPhase::Aborted);

        // Subsequent Esc while already Aborted is ignored.
        assert_eq!(state.on_key_press(53, true, 3_100), None);
    }

    #[test]
    fn external_key_pauses_unless_synthetic_or_disabled() {
        let mut state = PhysicalInputMonitorState::new();
        state.start(None);

        // Synthetic key is suppressed.
        state.record_synthetic_key(42, 100);
        assert_eq!(state.on_key_press(42, false, 150), None);
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // External key when disabled does not pause.
        state.set_pause_on_external_key(false);
        assert_eq!(state.on_key_press(42, false, 160), None);
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // External key when enabled pauses cleanly.
        state.set_pause_on_external_key(true);
        assert_eq!(
            state.on_key_press(42, false, 170),
            Some(SafetyEvent::PausedByHuman {
                message: PAUSED_BY_HUMAN_MESSAGE.to_owned(),
            })
        );
        assert_eq!(state.phase(), ExecutionPhase::PausedByHuman);
    }

    #[test]
    fn force_abort_transitions_to_aborted() {
        let mut state = PhysicalInputMonitorState::new();
        state.start(None);
        assert_eq!(state.force_abort(), SafetyEvent::Aborted);
        assert_eq!(state.phase(), ExecutionPhase::Aborted);
    }

    #[test]
    fn advance_anchor_tracks_synthetic_cursor_and_preserves_human_takeover() {
        let mut state = PhysicalInputMonitorState::new();
        state.start(Some(PointerPos { x: 10.0, y: 10.0 }));

        // Cross-process tagged synthetic event moves cursor far away and advances anchor.
        state.advance_anchor(PointerPos { x: 600.0, y: 400.0 });
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Small jitter around the new anchor does not pause.
        assert_eq!(
            state.on_pointer_move(PointerPos { x: 610.0, y: 405.0 }, 100),
            None
        );
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Human move > 16px from the new anchor pauses execution.
        assert!(matches!(
            state.on_pointer_move(PointerPos { x: 630.0, y: 400.0 }, 110),
            Some(SafetyEvent::PausedByHuman { .. })
        ));
    }

    #[test]
    fn pointer_pause_toggle_controls_pointer_takeover_and_re_anchors_cleanly() {
        let mut state = PhysicalInputMonitorState::new();
        assert!(state.pointer_pause());
        state.set_pointer_pause(false);
        assert!(!state.pointer_pause());

        state.start(Some(PointerPos { x: 10.0, y: 10.0 }));
        assert_eq!(
            state.on_pointer_move(PointerPos { x: 500.0, y: 400.0 }, 100),
            None
        );
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Re-enabling pointer_pause uses the updated cursor anchor rather than falsely tripping.
        state.set_pointer_pause(true);
        assert_eq!(
            state.on_pointer_move(PointerPos { x: 505.0, y: 405.0 }, 110),
            None
        );
        assert!(matches!(
            state.on_pointer_move(PointerPos { x: 540.0, y: 400.0 }, 120),
            Some(SafetyEvent::PausedByHuman { .. })
        ));
    }

    #[test]
    fn double_esc_abort_toggle_controls_panic_abort() {
        let mut state = PhysicalInputMonitorState::new();
        assert!(state.double_esc_abort());
        state.set_double_esc_abort(false);
        assert!(!state.double_esc_abort());

        state.start(None);
        assert_eq!(
            state.on_key_press(53, true, 1_000),
            Some(SafetyEvent::Interrupted)
        );
        assert_eq!(
            state.on_key_press(53, true, 1_200),
            Some(SafetyEvent::Interrupted)
        );
        assert_eq!(state.phase(), ExecutionPhase::Running);

        // Re-enabling double_esc_abort starts fresh (previous Esc press was not latched).
        state.set_double_esc_abort(true);
        assert_eq!(
            state.on_key_press(53, true, 1_300),
            Some(SafetyEvent::Interrupted)
        );
        assert_eq!(
            state.on_key_press(53, true, 1_500),
            Some(SafetyEvent::Aborted)
        );
        assert_eq!(state.phase(), ExecutionPhase::Aborted);
    }
}
