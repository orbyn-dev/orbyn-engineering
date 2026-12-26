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

const K_CG_ANNOTATED_SESSION_EVENT_TAP: u32 = 2;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_LISTEN_ONLY: u32 = 1;

const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
const K_CG_EVENT_SCROLL_WHEEL: u32 = 22;
const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
const K_CG_EVENT_RIGHT_MOUSE_DRAGGED: u32 = 7;
const K_CG_EVENT_KEY_DOWN: u32 = 10;
const K_CG_EVENT_OTHER_MOUSE_DRAGGED: u32 = 27;
const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
const K_CG_KEYBOARD_EVENT_AUTOREPEAT: u32 = 8;
const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;
const K_CG_EVENT_TARGET_UNIX_PROCESS_ID: u32 = 40;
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
    fn CGEventTapIsEnabled(tap: CFMachPortRef) -> bool;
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
    fn CFMachPortIsValid(port: CFMachPortRef) -> Boolean;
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

struct Monitor {
    run_loop: CFRunLoopRef,
    tap: CFMachPortRef,
}
// SAFETY: both objects have dedicated +1 retains. Only cross-thread run-loop
// stop and port status queries are made, serialized by the monitor mutex.
unsafe impl Send for Monitor {}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: the worker owns separate references until it detaches the tap.
        unsafe {
            CFRelease(self.tap.cast());
            CFRelease(self.run_loop.cast());
        }
    }
}

fn tap_enabled(tap: CFMachPortRef) -> bool {
    // SAFETY: both callers hold the tap alive through the entire query.
    !tap.is_null() && unsafe { CFMachPortIsValid(tap) != 0 && CGEventTapIsEnabled(tap) }
}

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

// LaunchServices starts the helper, so getppid() here would not identify Orbyn.
// Resolve the service's direct parent once, away from the event callback.
fn owning_shell_pid(service_pid: Option<u32>) -> Option<i32> {
    let pid = i32::try_from(service_pid?).ok().filter(|pid| *pid > 0)?;
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    // SAFETY: the output buffer is correctly sized and read only on a full write.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if got != size {
        return None;
    }
    // SAFETY: proc_pidinfo filled the entire structure.
    let parent = i32::try_from(unsafe { info.assume_init() }.pbi_ppid)
        .ok()
        .filter(|pid| *pid > 0)?;
    let mut path = [0_u8; 4096];
    // SAFETY: path is writable for the supplied length.
    let len = unsafe { libc::proc_pidpath(parent, path.as_mut_ptr().cast(), path.len() as u32) };
    let executable = path.get(..usize::try_from(len).ok()?)?;
    executable
        .ends_with(b"/orbyn-engineering")
        .then_some(parent)
}

fn is_shell_pointer(event_type: u32, target: i64, shell: Option<i32>) -> bool {
    matches!(
        event_type,
        K_CG_EVENT_LEFT_MOUSE_DOWN | K_CG_EVENT_MOUSE_MOVED
    ) && target > 0
        && shell.map(i64::from) == Some(target)
}

struct TapContext {
    shell_pid: Option<i32>,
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
        if !tap_enabled(ctx.tap_port) {
            ctx.stopped.store(true, Ordering::Release);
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

    // Only primary clicks and movement in the owning approval UI are exempt.
    // Other apps, unknown targets, drags, scrolls and keys still signal takeover.
    // SAFETY: CoreGraphics supplied a non-null event for this callback.
    let target = unsafe { CGEventGetIntegerValueField(event, K_CG_EVENT_TARGET_UNIX_PROCESS_ID) };
    if is_shell_pointer(event_type, target, ctx.shell_pid) {
        return event;
    }

    let now_ms = ctx.clock.elapsed().as_millis() as u64;
    let emitted =
        match event_type {
            K_CG_EVENT_LEFT_MOUSE_DOWN
            | K_CG_EVENT_RIGHT_MOUSE_DOWN
            | K_CG_EVENT_OTHER_MOUSE_DOWN
            | K_CG_EVENT_SCROLL_WHEEL
            | K_CG_EVENT_LEFT_MOUSE_DRAGGED
            | K_CG_EVENT_RIGHT_MOUSE_DRAGGED
            | K_CG_EVENT_OTHER_MOUSE_DRAGGED => ctx.state.lock().ok().map(|mut guard| match guard
                .on_pointer_intent()
            {
                Some(event) => vec![event, HelperEvent::SafetyStatusChanged(guard.status())],
                None => Vec::new(),
            }),
            K_CG_EVENT_MOUSE_MOVED => {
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
                    unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_AUTOREPEAT) }
                        != 0;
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
    monitor: Mutex<Option<Monitor>>,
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
        service_pid: Option<u32>,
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

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<Monitor, String>>(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped_worker = Arc::clone(&stopped);

        let hook_thread = std::thread::spawn(move || {
            let mask: u64 = (1_u64 << K_CG_EVENT_MOUSE_MOVED)
                | (1_u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
                | (1_u64 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
                | (1_u64 << K_CG_EVENT_OTHER_MOUSE_DOWN)
                | (1_u64 << K_CG_EVENT_SCROLL_WHEEL)
                | (1_u64 << K_CG_EVENT_LEFT_MOUSE_DRAGGED)
                | (1_u64 << K_CG_EVENT_RIGHT_MOUSE_DRAGGED)
                | (1_u64 << K_CG_EVENT_OTHER_MOUSE_DRAGGED)
                | (1_u64 << K_CG_EVENT_KEY_DOWN);

            let ctx_guard = RawBoxGuard(Box::into_raw(Box::new(TapContext {
                shell_pid: owning_shell_pid(service_pid),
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
                    K_CG_ANNOTATED_SESSION_EVENT_TAP,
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

            // SAFETY: the worker owns both objects. Retain separate references
            // for the monitor's cross-thread stop and status checks.
            let rl = unsafe { CFRunLoopGetCurrent() };
            unsafe {
                CFRetain(rl.cast());
                CFRetain(tap.cast());
                CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                CGEventTapEnable(tap, true);
            }

            if ready_tx.send(Ok(Monitor { run_loop: rl, tap })).is_err() {
                stopped_worker.store(true, Ordering::Release);
            }

            while !stopped_worker.load(Ordering::Acquire) {
                // SAFETY: runs this thread's own runloop in bounded 50ms slices.
                unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0) };
                // SAFETY: the worker retains the port until cleanup below.
                if unsafe { CFMachPortIsValid(tap) } == 0 {
                    stopped_worker.store(true, Ordering::Release);
                }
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
            Ok(Ok(monitor)) => Ok(Some(Self {
                stopped,
                monitor: Mutex::new(Some(monitor)),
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

    pub fn is_enabled(&self) -> bool {
        self.monitor.lock().is_ok_and(|guard| {
            guard
                .as_ref()
                .is_some_and(|monitor| tap_enabled(monitor.tap))
                && !self.stopped.load(Ordering::Acquire)
        })
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Ok(mut guard) = self.monitor.lock()
            && let Some(monitor) = guard.take()
        {
            // SAFETY: Monitor owns a retained reference until the end of this block.
            unsafe { CFRunLoopStop(monitor.run_loop) };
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
    fn only_primary_clicks_and_movement_targeting_the_owning_shell_are_exempt() {
        for kind in [K_CG_EVENT_LEFT_MOUSE_DOWN, K_CG_EVENT_MOUSE_MOVED] {
            assert!(is_shell_pointer(kind, 51, Some(51)));
            assert!(!is_shell_pointer(kind, 52, Some(51)));
            assert!(!is_shell_pointer(kind, 51, None));
            assert!(!is_shell_pointer(kind, 0, Some(0)));
            assert!(!is_shell_pointer(kind, -1, Some(-1)));
        }
        for kind in [
            K_CG_EVENT_KEY_DOWN,
            K_CG_EVENT_SCROLL_WHEEL,
            K_CG_EVENT_LEFT_MOUSE_DRAGGED,
            K_CG_EVENT_RIGHT_MOUSE_DOWN,
        ] {
            assert!(!is_shell_pointer(kind, 51, Some(51)));
        }
    }

    #[test]
    fn reenables_tap_on_both_timeout_and_user_input_disable() {
        assert!(should_reenable_tap(K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT));
        assert!(should_reenable_tap(K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT));
        assert!(!should_reenable_tap(K_CG_EVENT_MOUSE_MOVED));
        assert!(!should_reenable_tap(K_CG_EVENT_KEY_DOWN));
    }
}
