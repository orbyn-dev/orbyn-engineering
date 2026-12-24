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
