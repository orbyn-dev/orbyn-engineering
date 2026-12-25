//! Native macOS passive `CGEventTap` physical human-input hook running on a dedicated `CFRunLoop`.
//!
//! Started ONLY while safety monitoring is active, checks `AXIsProcessTrusted()` before creating
//! the tap so missing Accessibility never panics, suppresses cross-process synthetic events tagged
//! with `ORBYN_SYNTHETIC_EVENT_TAG` while advancing the cursor anchor, filters OS keyboard
//! autorepeat, and cleanly tears down the runloop and threads on stop or drop.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use orbyn_computer::HelperEvent;

use crate::safety::{PointerPos, SafetyStateMachine};

type Boolean = u8;
type CFIndex = isize;
type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFMachPortRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type CFRunLoopSourceRef = *mut c_void;
type CGEventTapProxy = *mut c_void;
type CGEventRef = *mut c_void;

type CGEventTapCallBack = unsafe extern "C" fn(
    proxy: CGEventTapProxy,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

const K_CG_SESSION_EVENT_TAP: u32 = 1;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_LISTEN_ONLY: u32 = 1;

const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
const K_CG_EVENT_RIGHT_MOUSE_DRAGGED: u32 = 7;
const K_CG_EVENT_KEY_DOWN: u32 = 10;
const K_CG_EVENT_OTHER_MOUSE_DRAGGED: u32 = 27;
const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
const K_CG_KEYBOARD_EVENT_AUTOREPEAT: u32 = 8;
const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;
const K_CG_EVENT_SOURCE_USER_DATA: u32 = 42;
const K_VK_ESCAPE: u16 = 53;

use orbyn_contracts::ORBYN_SYNTHETIC_EVENT_TAG;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> Boolean;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: CFStringRef;
    static kCFRunLoopDefaultMode: CFStringRef;
    fn CFRetain(value: CFTypeRef) -> CFTypeRef;
    fn CFRelease(value: CFTypeRef);
    fn CFMachPortCreateRunLoopSource(
        allocator: CFTypeRef,
        port: CFMachPortRef,
        order: CFIndex,
    ) -> CFRunLoopSourceRef;
    fn CFMachPortInvalidate(port: CFMachPortRef);
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRunInMode(
        mode: CFStringRef,
        seconds: f64,
        return_after_source_handled: Boolean,
    ) -> i32;
    fn CFRunLoopStop(rl: CFRunLoopRef);
}

struct SendRunLoop(CFRunLoopRef);
// SAFETY: `CFRunLoopStop` is documented thread-safe in Apple's CoreFoundation reference.
unsafe impl Send for SendRunLoop {}

struct RawBoxGuard<T>(*mut T);

impl<T> Drop for RawBoxGuard<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated via `Box::into_raw` and is only dropped after the
            // CFMachPort tap is disabled, invalidated, and released so no callback can race it.
            unsafe {
                drop(Box::from_raw(self.0));
            }
        }
    }
}

struct TapContext {
    state: Arc<Mutex<SafetyStateMachine>>,
    events_tx: Sender<Vec<HelperEvent>>,
    clock: Arc<Instant>,
    tap_port: CFMachPortRef,
    stopped: Arc<AtomicBool>,
}

#[inline]
fn should_reenable_tap(event_type: u32) -> bool {
    matches!(
        event_type,
        K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT | K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
    )
}

unsafe extern "C" fn tap_callback(
    _proxy: CGEventTapProxy,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    if user_info.is_null() {
        return event;
    }
    // SAFETY: `user_info` points to `TapContext` kept alive until after the runloop exits.
    let ctx = unsafe { &*(user_info as *const TapContext) };
    if ctx.stopped.load(Ordering::Acquire) {
        return event;
    }

    if should_reenable_tap(event_type) {
        if !ctx.tap_port.is_null() {
            // SAFETY: re-enables our own tap if macOS disabled it due to timeout or user input.
            unsafe { CGEventTapEnable(ctx.tap_port, true) };
        }
        return event;
    }

    if event.is_null() {
        return event;
    }

    // SAFETY: `event` is a valid CGEventRef passed by CoreGraphics.
    let user_data = unsafe { CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA) };
    if user_data == ORBYN_SYNTHETIC_EVENT_TAG {
        if matches!(
            event_type,
            K_CG_EVENT_MOUSE_MOVED
                | K_CG_EVENT_LEFT_MOUSE_DRAGGED
                | K_CG_EVENT_RIGHT_MOUSE_DRAGGED
                | K_CG_EVENT_OTHER_MOUSE_DRAGGED
        ) {
            // SAFETY: `event` is a valid pointer CGEventRef passed by CoreGraphics.
            let point = unsafe { CGEventGetLocation(event) };
            if let Ok(mut guard) = ctx.state.lock() {
                guard.advance_anchor(PointerPos {
                    x: point.x,
                    y: point.y,
                });
            }
        }
        return event;
    }

    let now_ms = ctx.clock.elapsed().as_millis() as u64;
    let emitted = match event_type {
        K_CG_EVENT_MOUSE_MOVED
        | K_CG_EVENT_LEFT_MOUSE_DRAGGED
        | K_CG_EVENT_RIGHT_MOUSE_DRAGGED
        | K_CG_EVENT_OTHER_MOUSE_DRAGGED => {
            // SAFETY: `event` is a valid CGEventRef passed by CoreGraphics.
            let point = unsafe { CGEventGetLocation(event) };
            ctx.state.lock().ok().map(|mut guard| {
                let mut out = Vec::new();
                if let Some(ev) = guard.on_pointer_move(
                    PointerPos {
                        x: point.x,
                        y: point.y,
                    },
                    now_ms,
                ) {
                    out.push(ev);
                    out.push(HelperEvent::SafetyStatusChanged(guard.status()));
                }
                out
            })
        }
        K_CG_EVENT_KEY_DOWN => {
            // SAFETY: `event` is a valid keyboard CGEventRef passed by CoreGraphics.
            let is_repeat =
                unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_AUTOREPEAT) } != 0;
            if is_repeat {
                return event;
            }
            // SAFETY: `event` is a valid keyboard CGEventRef passed by CoreGraphics.
            let raw_code =
                unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) };
            let Ok(key_code) = u16::try_from(raw_code) else {
                return event;
            };
            let is_escape = key_code == K_VK_ESCAPE;
            ctx.state.lock().ok().map(|mut guard| {
                let mut out = Vec::new();
                if let Some(ev) = guard.on_key_press(key_code, is_escape, now_ms) {
                    out.push(ev);
                    out.push(HelperEvent::SafetyStatusChanged(guard.status()));
                }
                out
            })
        }
        _ => None,
    };

    if let Some(events) = emitted
        && !events.is_empty()
    {
        let _ = ctx.events_tx.send(events);
    }
    event
}

/// Active macOS `CGEventTap` handle; automatically unhooks and joins threads on `Drop`.
pub struct MacInputHook {
    stopped: Arc<AtomicBool>,
    run_loop: Mutex<Option<SendRunLoop>>,
    hook_thread: Mutex<Option<JoinHandle<()>>>,
    dispatcher_thread: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for MacInputHook {
    fn drop(&mut self) {
        self.stop();
    }
}

impl MacInputHook {
    /// Starts the passive `CGEventTap` if Accessibility is granted. Returns `Ok(None)` without
    /// panicking when Accessibility permission has not been granted yet.
    pub fn start(
        state: Arc<Mutex<SafetyStateMachine>>,
        clock: Arc<Instant>,
        on_event: Arc<dyn Fn(HelperEvent) + Send + Sync>,
    ) -> Result<Option<Self>, String> {
        // SAFETY: takes no arguments and only reads the Accessibility grant.
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Ok(None);
        }

        let (events_tx, events_rx) = mpsc::channel::<Vec<HelperEvent>>();
        let dispatcher_thread = std::thread::spawn(move || {
            for batch in events_rx {
                for event in batch {
                    on_event(event);
                }
            }
        });

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<SendRunLoop, String>>(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped_worker = Arc::clone(&stopped);

        let hook_thread = std::thread::spawn(move || {
            let mask: u64 = (1_u64 << K_CG_EVENT_MOUSE_MOVED)
                | (1_u64 << K_CG_EVENT_LEFT_MOUSE_DRAGGED)
                | (1_u64 << K_CG_EVENT_RIGHT_MOUSE_DRAGGED)
                | (1_u64 << K_CG_EVENT_OTHER_MOUSE_DRAGGED)
                | (1_u64 << K_CG_EVENT_KEY_DOWN);

            let ctx_guard = RawBoxGuard(Box::into_raw(Box::new(TapContext {
                state,
                events_tx,
                clock,
                tap_port: std::ptr::null_mut(),
                stopped: Arc::clone(&stopped_worker),
            })));
            let ctx_ptr = ctx_guard.0;

            // SAFETY: `ctx_ptr` was created via `Box::into_raw` and remains valid without active
            // Rust references until `ctx_guard` drops after `CFMachPortInvalidate` + `CFRelease`.
            let tap = unsafe {
                CGEventTapCreate(
                    K_CG_SESSION_EVENT_TAP,
                    K_CG_HEAD_INSERT_EVENT_TAP,
                    K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
                    mask,
                    tap_callback,
                    ctx_ptr.cast(),
                )
            };
            if tap.is_null() {
                let _ = ready_tx.send(Err("CGEventTapCreate returned null".to_owned()));
                return;
            }
            // SAFETY: tap is not yet added to any runloop or enabled, so no callback can run yet.
            unsafe {
                (*ctx_ptr).tap_port = tap;
            }

            // SAFETY: `tap` is a valid non-null CFMachPortRef.
            let source = unsafe { CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0) };
            if source.is_null() {
                unsafe {
                    CFMachPortInvalidate(tap);
                    CFRelease(tap.cast());
                }
                let _ =
                    ready_tx.send(Err("CFMachPortCreateRunLoopSource returned null".to_owned()));
                return;
            }

            // SAFETY: called on this dedicated thread; retaining `rl` gives `MacInputHook`
            // its own +1 reference for thread-safe `CFRunLoopStop`.
            let rl = unsafe { CFRunLoopGetCurrent() };
            unsafe {
                CFRetain(rl.cast());
                CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                CGEventTapEnable(tap, true);
            }

            let _ = ready_tx.send(Ok(SendRunLoop(rl)));

            while !stopped_worker.load(Ordering::Acquire) {
                // SAFETY: runs this thread's own runloop in bounded 50ms slices.
                unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0) };
            }

            // SAFETY: disable, detach, invalidate, and release CoreFoundation objects in order
            // BEFORE dropping `ctx_guard`.
            unsafe {
                CGEventTapEnable(tap, false);
                CFRunLoopRemoveSource(rl, source, kCFRunLoopCommonModes);
                CFMachPortInvalidate(tap);
                CFRelease(source.cast());
                CFRelease(tap.cast());
            }
            drop(ctx_guard);
        });

        match ready_rx.recv() {
            Ok(Ok(rl)) => Ok(Some(Self {
                stopped,
                run_loop: Mutex::new(Some(rl)),
                hook_thread: Mutex::new(Some(hook_thread)),
                dispatcher_thread: Mutex::new(Some(dispatcher_thread)),
            })),
            Ok(Err(err)) => {
                let _ = hook_thread.join();
                let _ = dispatcher_thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = hook_thread.join();
                let _ = dispatcher_thread.join();
                Err("macOS input hook thread exited before initialization".to_owned())
            }
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Ok(mut guard) = self.run_loop.lock()
            && let Some(rl) = guard.take()
        {
            // SAFETY: `rl.0` holds our +1 retain from `CFRetain`; stop then release it.
            unsafe {
                CFRunLoopStop(rl.0);
                CFRelease(rl.0.cast());
            }
        }
        if let Ok(mut guard) = self.hook_thread.lock()
            && let Some(handle) = guard.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
        if let Ok(mut guard) = self.dispatcher_thread.lock()
            && let Some(handle) = guard.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reenables_tap_on_both_timeout_and_user_input_disable() {
        assert!(should_reenable_tap(K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT));
        assert!(should_reenable_tap(K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT));
        assert!(!should_reenable_tap(K_CG_EVENT_MOUSE_MOVED));
        assert!(!should_reenable_tap(K_CG_EVENT_KEY_DOWN));
    }
}
