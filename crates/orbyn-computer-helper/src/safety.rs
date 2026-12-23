//! Safety backend trait and minimal placeholder controller (full state machine & macOS CGEventTap follow in PR 1C).

use orbyn_computer::{HelperEvent, HelperSafetyStatus};
use tokio::sync::broadcast;

/// Platform/test seam for controlling physical human-input safety monitoring.
pub trait SafetyBackend: Send + Sync {
    fn start(
        &self,
        pointer_pause: bool,
        double_esc_abort: bool,
        initial_anchor: Option<(f64, f64)>,
    ) -> HelperSafetyStatus;
    fn configure(
        &self,
        pointer_pause: Option<bool>,
        double_esc_abort: Option<bool>,
    ) -> HelperSafetyStatus;
    fn stop(&self) -> HelperSafetyStatus;
    fn panic_stop(&self) -> HelperSafetyStatus;
    fn status(&self) -> HelperSafetyStatus;
    fn subscribe(&self) -> broadcast::Receiver<HelperEvent>;
}

/// Minimal default [`SafetyBackend`] stub until the full state machine and native hook land.
pub struct HelperSafetyController {
    events_tx: broadcast::Sender<HelperEvent>,
}

impl Default for HelperSafetyController {
    fn default() -> Self {
        Self::new()
    }
}

impl HelperSafetyController {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(16);
        Self { events_tx }
    }
}

impl SafetyBackend for HelperSafetyController {
    fn start(
        &self,
        pointer_pause: bool,
        double_esc_abort: bool,
        _initial_anchor: Option<(f64, f64)>,
    ) -> HelperSafetyStatus {
        HelperSafetyStatus {
            active: true,
            paused_by_human: false,
            aborted_by_esc: false,
            pointer_pause,
            double_esc_abort,
        }
    }

    fn configure(
        &self,
        pointer_pause: Option<bool>,
        double_esc_abort: Option<bool>,
    ) -> HelperSafetyStatus {
        HelperSafetyStatus {
            active: false,
            paused_by_human: false,
            aborted_by_esc: false,
            pointer_pause: pointer_pause.unwrap_or(true),
            double_esc_abort: double_esc_abort.unwrap_or(true),
        }
    }

    fn stop(&self) -> HelperSafetyStatus {
        HelperSafetyStatus {
            active: false,
            paused_by_human: false,
            aborted_by_esc: false,
            pointer_pause: true,
            double_esc_abort: true,
        }
    }

    fn panic_stop(&self) -> HelperSafetyStatus {
        HelperSafetyStatus {
            active: false,
            paused_by_human: false,
            aborted_by_esc: true,
            pointer_pause: true,
            double_esc_abort: true,
        }
    }

    fn status(&self) -> HelperSafetyStatus {
        HelperSafetyStatus {
            active: false,
            paused_by_human: false,
            aborted_by_esc: false,
            pointer_pause: true,
            double_esc_abort: true,
        }
    }

    fn subscribe(&self) -> broadcast::Receiver<HelperEvent> {
        self.events_tx.subscribe()
    }
}
