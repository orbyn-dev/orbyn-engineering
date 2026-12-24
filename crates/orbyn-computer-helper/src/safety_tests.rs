use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_computer::HelperEvent;

use super::{HelperSafetyController, SafetyBackend, SafetyHookHandle, stop_hook_on_abort};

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
