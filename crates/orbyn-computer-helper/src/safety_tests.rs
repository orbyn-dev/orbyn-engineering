use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_computer::HelperEvent;

use super::{
    HelperSafetyController, POINTER_TAKEOVER_THRESHOLD_PX, PointerPos, SafetyBackend,
    SafetyHookHandle, SafetyStateMachine, stop_hook_on_abort,
};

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

struct SpyHook(Arc<AtomicBool>);

impl SafetyHookHandle for SpyHook {
    fn is_enabled(&self) -> bool {
        !self.0.load(Ordering::Acquire)
    }

    fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn double_esc_abort_stops_active_safety_hook_cleanly() {
    let ctrl = HelperSafetyController::without_native_hook();
    ctrl.start(true, true, None);
    let stopped = Arc::new(AtomicBool::new(false));
    *ctrl.hook.lock().unwrap() = Some(Box::new(SpyHook(Arc::clone(&stopped))));

    assert_eq!(ctrl.inject_key_press(53, true, 100), None);
    assert!(!stopped.load(Ordering::SeqCst));
    assert_eq!(
        ctrl.inject_key_press(53, true, 400),
        Some(HelperEvent::AbortedByEsc)
    );
    assert!(stopped.load(Ordering::SeqCst));
    assert!(ctrl.hook.lock().unwrap().is_none());

    // Callback-driven AbortedByEsc stops only the matching hook generation.
    let s2 = Arc::new(AtomicBool::new(false));
    *ctrl.hook.lock().unwrap() = Some(Box::new(SpyHook(Arc::clone(&s2))));
    let run_gen = ctrl.hook_gen.load(Ordering::SeqCst);
    stop_hook_on_abort(
        &HelperEvent::AbortedByEsc,
        &ctrl.hook,
        &ctrl.hook_gen,
        run_gen + 1,
    );
    assert!(!s2.load(Ordering::SeqCst));
    stop_hook_on_abort(
        &HelperEvent::AbortedByEsc,
        &ctrl.hook,
        &ctrl.hook_gen,
        run_gen,
    );
    assert!(s2.load(Ordering::SeqCst));
}

#[test]
fn pointer_intent_pauses_without_motion_and_respects_configuration() {
    let mut state = SafetyStateMachine::new();
    state.start(false, true, None);
    assert_eq!(state.on_pointer_intent(), None);
    state.configure(Some(true), None);
    assert!(matches!(
        state.on_pointer_intent(),
        Some(HelperEvent::PausedByHuman { delta_px: None, .. })
    ));
    assert_eq!(state.on_pointer_intent(), None);
    assert_eq!(state.on_escape_press(1), None);
    assert_eq!(state.on_escape_press(2), Some(HelperEvent::AbortedByEsc));
}

#[test]
fn stopping_or_restarting_cannot_replay_input_queued_before_takeover() {
    let safety = HelperSafetyController::without_native_hook();
    safety.start(true, true, None);
    let before = safety.input_ticket().unwrap();
    safety.inject_key_press(10, false, 30);
    assert_eq!(safety.input_ticket(), None);
    safety.stop();
    assert_eq!(safety.input_ticket(), None);
    safety.start(true, true, None);
    assert_ne!(before, safety.input_ticket().unwrap());
    safety.panic_stop();
    assert_eq!(safety.input_ticket(), None);
}

#[test]
fn native_input_requires_an_installed_hook_and_completed_start() {
    // Simulate the native controller without requesting OS permissions.
    let mut safety = HelperSafetyController::without_native_hook();
    safety.enable_native_hook = true;
    assert_eq!(safety.input_ticket(), None);
    safety.lock_state().start(true, true, None);
    assert_eq!(safety.input_ticket(), None);
    assert!(!safety.finish_start().active);
    assert_eq!(safety.input_ticket(), None);

    let lifecycle = safety.lifecycle_lock.lock().unwrap();
    safety.lock_state().start(true, true, None);
    let disabled = Arc::new(AtomicBool::new(false));
    *safety.hook.lock().unwrap() = Some(Box::new(SpyHook(Arc::clone(&disabled))));
    assert!(safety.finish_start().active);
    assert_eq!(safety.input_ticket(), None);
    drop(lifecycle);
    assert!(safety.input_ticket().is_some());
    disabled.store(true, Ordering::Release);
    assert_eq!(safety.input_ticket(), None);
    assert!(!safety.finish_start().active);
    safety.stop_native_hook();
    assert_eq!(safety.input_ticket(), None);
}
