//! Physical human-input safety state machine and live event broadcaster for `orbyn-computer-helper`.
//!
//! Tracks pointer takeover (`> 16.0px` Euclidean distance), double-`Esc` panic abort (`<= 1000ms`),
//! external key takeover, synthetic event suppression, and broadcasts live [`HelperEvent`] updates
//! to all authenticated IPC subscribers.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "macos")]
use std::time::Instant;

use orbyn_computer::{HelperEvent, HelperSafetyStatus};
use tokio::sync::broadcast;

/// Physical pointer movement exceeding this Euclidean distance (logical px) pauses execution.
pub const POINTER_TAKEOVER_THRESHOLD_PX: f64 = 16.0;

pub use orbyn_contracts::DOUBLE_ESC_WINDOW_MS;

/// Window during which a recorded synthetic event matches an incoming OS hook event.
pub const SYNTHETIC_SUPPRESSION_WINDOW_MS: u64 = 250;

/// Tolerance in logical pixels when matching a synthetic pointer move against OS coordinates.
const SYNTHETIC_POINTER_TOLERANCE_PX: f64 = 2.0;

/// Maximum queued synthetic suppression records kept in memory.
const MAX_SYNTHETIC_QUEUE: usize = 64;

/// User-facing reason emitted when human takeover pauses Computer Use.
pub const PAUSED_BY_HUMAN_MESSAGE: &str = "Paused — you took control";

const EVENT_CHANNEL_CAPACITY: usize = 128;

/// Logical desktop pointer position.
#[derive(Debug, Clone, Copy, PartialEq)]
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Running,
    PausedByHuman,
    Aborted,
}

/// Pure Rust safety state machine testable on all platforms.
#[derive(Debug, Clone)]
pub struct SafetyStateMachine {
    phase: Phase,
    anchor: Option<PointerPos>,
    last_esc_ms: Option<u64>,
    pointer_pause: bool,
    double_esc_abort: bool,
    pause_on_external_key: bool,
    synthetic_pointers: VecDeque<(PointerPos, u64)>,
    synthetic_keys: VecDeque<(u16, u64)>,
}

impl Default for SafetyStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl SafetyStateMachine {
    pub fn new() -> Self {
        Self {
            phase: Phase::Idle,
            anchor: None,
            last_esc_ms: None,
            pointer_pause: true,
            double_esc_abort: true,
            pause_on_external_key: true,
            synthetic_pointers: VecDeque::new(),
            synthetic_keys: VecDeque::new(),
        }
    }

    pub fn status(&self) -> HelperSafetyStatus {
        HelperSafetyStatus {
            active: self.phase == Phase::Running,
            paused_by_human: self.phase == Phase::PausedByHuman,
            aborted_by_esc: self.phase == Phase::Aborted,
            pointer_pause: self.pointer_pause,
            double_esc_abort: self.double_esc_abort,
        }
    }

    pub fn start(
        &mut self,
        pointer_pause: bool,
        double_esc_abort: bool,
        initial_anchor: Option<PointerPos>,
    ) -> HelperSafetyStatus {
        self.phase = Phase::Running;
        self.pointer_pause = pointer_pause;
        self.double_esc_abort = double_esc_abort;
        self.anchor = initial_anchor.filter(PointerPos::is_valid);
        self.last_esc_ms = None;
        self.synthetic_pointers.clear();
        self.synthetic_keys.clear();
        self.status()
    }

    pub fn configure(
        &mut self,
        pointer_pause: Option<bool>,
        double_esc_abort: Option<bool>,
    ) -> HelperSafetyStatus {
        if let Some(enabled) = pointer_pause {
            self.pointer_pause = enabled;
        }
        if let Some(enabled) = double_esc_abort {
            self.double_esc_abort = enabled;
            if !enabled {
                self.last_esc_ms = None;
            }
        }
        self.status()
    }

    pub fn stop(&mut self) -> HelperSafetyStatus {
        self.phase = Phase::Idle;
        self.anchor = None;
        self.last_esc_ms = None;
        self.synthetic_pointers.clear();
        self.synthetic_keys.clear();
        self.status()
    }

    pub fn force_abort(&mut self) -> (HelperEvent, HelperSafetyStatus) {
        self.phase = Phase::Aborted;
        self.last_esc_ms = None;
        self.synthetic_pointers.clear();
        self.synthetic_keys.clear();
        (HelperEvent::AbortedByEsc, self.status())
    }

    pub fn set_pause_on_external_key(&mut self, enabled: bool) {
        self.pause_on_external_key = enabled;
    }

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

    pub fn advance_anchor(&mut self, pos: PointerPos) {
        if self.phase == Phase::Running && pos.is_valid() {
            self.anchor = Some(pos);
        }
    }

    pub fn record_synthetic_key(&mut self, key_code: u16, at_ms: u64) {
        self.prune_synthetic(at_ms);
        if self.synthetic_keys.len() >= MAX_SYNTHETIC_QUEUE {
            self.synthetic_keys.pop_front();
        }
        self.synthetic_keys.push_back((key_code, at_ms));
    }

    pub fn on_pointer_move(&mut self, pos: PointerPos, at_ms: u64) -> Option<HelperEvent> {
        if self.phase != Phase::Running || !pos.is_valid() {
            return None;
        }
        self.prune_synthetic(at_ms);
        if let Some(idx) = self
            .synthetic_pointers
            .iter()
            .position(|(target, _)| target.distance_to(pos) <= SYNTHETIC_POINTER_TOLERANCE_PX)
        {
            self.synthetic_pointers.remove(idx);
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
        let delta = anchor.distance_to(pos);
        if delta > POINTER_TAKEOVER_THRESHOLD_PX {
            self.phase = Phase::PausedByHuman;
            return Some(HelperEvent::PausedByHuman {
                reason: PAUSED_BY_HUMAN_MESSAGE.to_owned(),
                delta_px: Some(delta),
            });
        }
        None
    }

    pub fn on_escape_press(&mut self, at_ms: u64) -> Option<HelperEvent> {
        if !matches!(self.phase, Phase::Running | Phase::PausedByHuman) {
            return None;
        }
        if !self.double_esc_abort {
            self.last_esc_ms = None;
            return None;
        }
        if let Some(prev) = self.last_esc_ms
            && at_ms.saturating_sub(prev) <= DOUBLE_ESC_WINDOW_MS
        {
            self.phase = Phase::Aborted;
            self.last_esc_ms = None;
            self.synthetic_pointers.clear();
            self.synthetic_keys.clear();
            return Some(HelperEvent::AbortedByEsc);
        }
        self.last_esc_ms = Some(at_ms);
        None
    }

    pub fn on_key_press(
        &mut self,
        key_code: u16,
        is_escape: bool,
        at_ms: u64,
    ) -> Option<HelperEvent> {
        if is_escape {
            return self.on_escape_press(at_ms);
        }
        if self.phase != Phase::Running {
            return None;
        }
        self.prune_synthetic(at_ms);
        if let Some(idx) = self
            .synthetic_keys
            .iter()
            .position(|(code, _)| *code == key_code)
        {
            self.synthetic_keys.remove(idx);
            return None;
        }
        if self.pause_on_external_key {
            self.phase = Phase::PausedByHuman;
            return Some(HelperEvent::PausedByHuman {
                reason: PAUSED_BY_HUMAN_MESSAGE.to_owned(),
                delta_px: None,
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

trait SafetyHookHandle: Send {
    fn stop(&self);
}

#[cfg(target_os = "macos")]
impl SafetyHookHandle for crate::safety_macos::MacInputHook {
    fn stop(&self) {
        Self::stop(self);
    }
}

type HookSlot = Mutex<Option<Box<dyn SafetyHookHandle>>>;

fn take_and_stop_hook(slot: &HookSlot) {
    let hook = slot.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(hook) = hook {
        hook.stop();
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn stop_hook_on_abort(event: &HelperEvent, slot: &HookSlot, hook_gen: &AtomicU64, run_gen: u64) {
    if matches!(event, HelperEvent::AbortedByEsc) && hook_gen.load(Ordering::SeqCst) == run_gen {
        take_and_stop_hook(slot);
    }
}

/// Default [`SafetyBackend`] wrapping [`SafetyStateMachine`] and (on macOS) [`crate::safety_macos::MacInputHook`].
pub struct HelperSafetyController {
    state: Arc<Mutex<SafetyStateMachine>>,
    lifecycle_lock: Mutex<()>,
    events_tx: broadcast::Sender<HelperEvent>,
    hook: Arc<HookSlot>,
    hook_gen: Arc<AtomicU64>,
    #[cfg(target_os = "macos")]
    clock: Arc<Instant>,
    #[cfg(target_os = "macos")]
    enable_native_hook: bool,
}

impl Default for HelperSafetyController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HelperSafetyController {
    fn drop(&mut self) {
        self.stop_native_hook();
    }
}

impl HelperSafetyController {
    /// Creates a production safety controller (enabling macOS `CGEventTap` while active).
    pub fn new() -> Self {
        Self::build(true)
    }

    /// Creates a pure state-machine safety controller without OS event hooks (ideal for tests).
    pub fn without_native_hook() -> Self {
        Self::build(false)
    }

    fn build(enable_native_hook: bool) -> Self {
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        #[cfg(not(target_os = "macos"))]
        let _ = enable_native_hook;
        Self {
            state: Arc::new(Mutex::new(SafetyStateMachine::new())),
            lifecycle_lock: Mutex::new(()),
            events_tx,
            hook: Arc::new(Mutex::new(None)),
            hook_gen: Arc::new(AtomicU64::new(0)),
            #[cfg(target_os = "macos")]
            clock: Arc::new(Instant::now()),
            #[cfg(target_os = "macos")]
            enable_native_hook,
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, SafetyStateMachine> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn stop_native_hook(&self) {
        self.hook_gen.fetch_add(1, Ordering::SeqCst);
        take_and_stop_hook(&self.hook);
    }

    fn start_native_hook(&self) {
        #[cfg(target_os = "macos")]
        {
            if !self.enable_native_hook {
                return;
            }
            let mut slot = self.hook.lock().unwrap_or_else(|p| p.into_inner());
            if slot.is_some() {
                return;
            }
            let run_gen = self.hook_gen.fetch_add(1, Ordering::SeqCst) + 1;
            let (tx, hook_slot, hook_gen) = (
                self.events_tx.clone(),
                Arc::clone(&self.hook),
                Arc::clone(&self.hook_gen),
            );
            let on_event: Arc<dyn Fn(HelperEvent) + Send + Sync> = Arc::new(move |event| {
                stop_hook_on_abort(&event, &hook_slot, &hook_gen, run_gen);
                let _ = tx.send(event);
            });
            match crate::safety_macos::MacInputHook::start(
                Arc::clone(&self.state),
                Arc::clone(&self.clock),
                on_event,
            ) {
                Ok(Some(hook)) => *slot = Some(Box::new(hook)),
                Ok(None) => tracing::debug!("macOS CGEventTap skipped (Accessibility not granted)"),
                Err(err) => tracing::warn!("failed to start macOS CGEventTap: {err}"),
            }
        }
    }

    fn emit_input_event(
        &self,
        event: Option<HelperEvent>,
        status: HelperSafetyStatus,
    ) -> Option<HelperEvent> {
        if let Some(ref ev) = event {
            if matches!(ev, HelperEvent::AbortedByEsc) {
                self.stop_native_hook();
            }
            let _ = self.events_tx.send(ev.clone());
            let _ = self
                .events_tx
                .send(HelperEvent::SafetyStatusChanged(status));
        }
        event
    }

    /// Feeds a pointer movement into the state machine and broadcasts any resulting events.
    pub fn inject_pointer_move(&self, x: f64, y: f64, at_ms: u64) -> Option<HelperEvent> {
        let (ev, status) = {
            let mut guard = self.lock_state();
            (
                guard.on_pointer_move(PointerPos { x, y }, at_ms),
                guard.status(),
            )
        };
        self.emit_input_event(ev, status)
    }

    /// Feeds a key press into the state machine and broadcasts any resulting events.
    pub fn inject_key_press(
        &self,
        key_code: u16,
        is_escape: bool,
        at_ms: u64,
    ) -> Option<HelperEvent> {
        let (ev, status) = {
            let mut guard = self.lock_state();
            (
                guard.on_key_press(key_code, is_escape, at_ms),
                guard.status(),
            )
        };
        self.emit_input_event(ev, status)
    }
}

impl SafetyBackend for HelperSafetyController {
    fn start(
        &self,
        pointer_pause: bool,
        double_esc_abort: bool,
        initial_anchor: Option<(f64, f64)>,
    ) -> HelperSafetyStatus {
        let _lifecycle = self
            .lifecycle_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let anchor = initial_anchor.map(|(x, y)| PointerPos { x, y });
        let status = self
            .lock_state()
            .start(pointer_pause, double_esc_abort, anchor);
        self.start_native_hook();
        let _ = self
            .events_tx
            .send(HelperEvent::SafetyStatusChanged(status.clone()));
        status
    }

    fn configure(
        &self,
        pointer_pause: Option<bool>,
        double_esc_abort: Option<bool>,
    ) -> HelperSafetyStatus {
        let status = self.lock_state().configure(pointer_pause, double_esc_abort);
        let _ = self
            .events_tx
            .send(HelperEvent::SafetyStatusChanged(status.clone()));
        status
    }

    fn stop(&self) -> HelperSafetyStatus {
        let _lifecycle = self
            .lifecycle_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.stop_native_hook();
        let status = self.lock_state().stop();
        let _ = self
            .events_tx
            .send(HelperEvent::SafetyStatusChanged(status.clone()));
        status
    }

    fn panic_stop(&self) -> HelperSafetyStatus {
        let _lifecycle = self
            .lifecycle_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.stop_native_hook();
        let (event, status) = self.lock_state().force_abort();
        let _ = self.events_tx.send(event);
        let _ = self
            .events_tx
            .send(HelperEvent::SafetyStatusChanged(status.clone()));
        status
    }

    fn status(&self) -> HelperSafetyStatus {
        self.lock_state().status()
    }

    fn subscribe(&self) -> broadcast::Receiver<HelperEvent> {
        self.events_tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_over_16px_pauses_and_synthetic_advances_anchor() {
        let mut sm = SafetyStateMachine::new();
        let status = sm.start(true, true, Some(PointerPos { x: 100.0, y: 100.0 }));
        assert!(status.active);

        assert_eq!(
            sm.on_pointer_move(PointerPos { x: 116.0, y: 100.0 }, 50),
            None
        );

        sm.record_synthetic_pointer(PointerPos { x: 400.0, y: 400.0 }, 100);
        assert_eq!(
            sm.on_pointer_move(PointerPos { x: 401.0, y: 400.0 }, 120),
            None
        );
        assert!(sm.status().active);

        let ev = sm.on_pointer_move(PointerPos { x: 420.0, y: 400.0 }, 130);
        assert!(matches!(
            ev,
            Some(HelperEvent::PausedByHuman {
                delta_px: Some(d),
                ..
            }) if d > POINTER_TAKEOVER_THRESHOLD_PX
        ));
        assert!(sm.status().paused_by_human);
        assert!(!sm.status().active);
    }

    #[test]
    fn double_esc_within_1000ms_aborts_and_respects_toggle() {
        let mut sm = SafetyStateMachine::new();
        sm.start(true, true, None);
        assert_eq!(sm.on_key_press(53, true, 1_000), None);
        assert_eq!(sm.on_key_press(53, true, 2_001), None);
        assert_eq!(
            sm.on_key_press(53, true, 3_001),
            Some(HelperEvent::AbortedByEsc)
        );
        assert!(sm.status().aborted_by_esc);

        sm.start(true, false, None);
        assert_eq!(sm.on_key_press(53, true, 100), None);
        assert_eq!(sm.on_key_press(53, true, 200), None);
        assert!(sm.status().active);
    }
}

#[cfg(test)]
#[path = "safety_tests.rs"]
mod hook_tests;
