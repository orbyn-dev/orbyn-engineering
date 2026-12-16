//! macOS native power, Low Power Mode, and screen-lock observers.
//!
//! Uses IOKit (`IOPowerSources`), CoreGraphics (`CGSessionCopyCurrentDictionary`),
//! CoreFoundation (`CFNotificationCenterGetDistributedCenter` + `CFRunLoop`), and
//! Foundation (`NSProcessInfo` + `NSNotificationCenter`) so idle monitoring spawns
//! zero subprocesses and performs zero periodic polling.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::NSString;

use super::ffi::{
    CF_NOTIFICATION_DELIVER_IMMEDIATELY, CFArrayGetCount, CFArrayGetValueAtIndex,
    CFBooleanGetTypeID, CFBooleanGetValue, CFDictionaryGetValue, CFDictionaryRef, CFGetTypeID,
    CFNotificationCenterAddObserver, CFNotificationCenterGetDistributedCenter,
    CFNotificationCenterRef, CFNotificationCenterRemoveEveryObserver, CFRelease,
    CFRunLoopAddSource, CFRunLoopGetCurrent, CFRunLoopRef, CFRunLoopRemoveSource, CFRunLoopRun,
    CFRunLoopSourceContext, CFRunLoopSourceCreate, CFRunLoopSourceInvalidate, CFRunLoopSourceRef,
    CFRunLoopSourceSignal, CFRunLoopStop, CFRunLoopWakeUp, CFStringRef,
    CGSessionCopyCurrentDictionary, Cf, IOPSCopyPowerSourcesInfo, IOPSCopyPowerSourcesList,
    IOPSCreateLimitedPowerNotification, IOPSGetPowerSourceDescription,
    IOPSGetProvidingPowerSourceType, IOPSNotificationCreateRunLoopSource, cf_string,
    cf_string_equals, kCFRunLoopDefaultMode,
};
use super::{PowerSnapshot, PowerStateTracker};

const SCREEN_LOCKED_NOTIFICATION: &str = "com.apple.screenIsLocked";
const SCREEN_UNLOCKED_NOTIFICATION: &str = "com.apple.screenIsUnlocked";
const LOW_POWER_NOTIFICATION: &str = "NSProcessInfoPowerStateDidChangeNotification";
const SCREEN_LOCKED_KEY: &str = "CGSSessionScreenIsLocked";
const POWER_SOURCE_STATE_KEY: &str = "Power Source State";
const BATTERY_POWER_VALUE: &str = "Battery Power";

/// Owned `CFRunLoopRef` + version-0 stop `CFRunLoopSourceRef` shared with the controller thread.
struct RunLoopStopper {
    run_loop: CFRunLoopRef,
    stop_source: CFRunLoopSourceRef,
}

// SAFETY: `CFRunLoopStop`, `CFRunLoopWakeUp`, `CFRunLoopSourceSignal`, and `CFRelease` are
// documented thread-safe by Apple CoreFoundation.
unsafe impl Send for RunLoopStopper {}

impl RunLoopStopper {
    fn signal_stop(&self) {
        // SAFETY: both pointers are retained for the lifetime of `self`. Signaling the version-0
        // source before waking/stopping closes the race if `stop()` runs before `CFRunLoopRun()`.
        unsafe {
            CFRunLoopSourceSignal(self.stop_source);
            CFRunLoopWakeUp(self.run_loop);
            CFRunLoopStop(self.run_loop);
        }
    }
}

impl Drop for RunLoopStopper {
    fn drop(&mut self) {
        // SAFETY: both pointers hold a +1 retain acquired when constructing `RunLoopStopper`.
        unsafe {
            CFRelease(self.stop_source.cast_const());
            CFRelease(self.run_loop.cast_const());
        }
    }
}

/// Reads whether the Mac is currently drawing from internal battery power via IOKit.
pub(super) fn read_on_battery() -> bool {
    let Some(battery_label) = cf_string(BATTERY_POWER_VALUE) else {
        return false;
    };
    // SAFETY: `IOPSCopyPowerSourcesInfo` returns a +1 CoreFoundation snapshot or null.
    let Some(blob) = Cf::owned(unsafe { IOPSCopyPowerSourcesInfo() }) else {
        return false;
    };
    // SAFETY: `blob` is a live power-sources snapshot; `IOPSGetProvidingPowerSourceType` follows
    // the Get rule and returns a borrowed CFString or null.
    let providing = unsafe { IOPSGetProvidingPowerSourceType(blob.as_ptr()) };
    if !providing.is_null() {
        return cf_string_equals(providing, &battery_label);
    }

    // Fallback: inspect each power source description dictionary if the summary helper is null.
    let Some(state_key) = cf_string(POWER_SOURCE_STATE_KEY) else {
        return false;
    };
    // SAFETY: `blob` is a live snapshot; `IOPSCopyPowerSourcesList` returns a +1 CFArray or null.
    let Some(list) = Cf::owned(unsafe { IOPSCopyPowerSourcesList(blob.as_ptr()) }) else {
        return false;
    };
    // SAFETY: `list` is a live CFArray.
    let count = unsafe { CFArrayGetCount(list.as_ptr()) };
    for index in 0..count {
        // SAFETY: `index` is within `0..count` for `list`.
        let ps = unsafe { CFArrayGetValueAtIndex(list.as_ptr(), index) };
        if ps.is_null() {
            continue;
        }
        // SAFETY: `blob` and `ps` are live; `IOPSGetPowerSourceDescription` returns a borrowed
        // CFDictionary owned by `blob`, or null.
        let desc = unsafe { IOPSGetPowerSourceDescription(blob.as_ptr(), ps) };
        if desc.is_null() {
            continue;
        }
        // SAFETY: `desc` is a live CFDictionary and `state_key` is a live CFString.
        let state = unsafe { CFDictionaryGetValue(desc, state_key.as_ptr()) };
        if cf_string_equals(state, &battery_label) {
            return true;
        }
    }
    false
}

/// Reads `NSProcessInfo.processInfo.isLowPowerModeEnabled` natively via Objective-C runtime.
pub(super) fn read_low_power_mode() -> bool {
    let Some(cls) = AnyClass::get(c"NSProcessInfo") else {
        return false;
    };
    // SAFETY: `NSProcessInfo` responds to `+processInfo` and `-isLowPowerModeEnabled` (macOS 12+).
    unsafe {
        let info: *const AnyObject = msg_send![cls, processInfo];
        if info.is_null() {
            return false;
        }
        msg_send![info, isLowPowerModeEnabled]
    }
}

/// Reads whether the macOS session screen is currently locked via CoreGraphics.
pub(super) fn read_screen_locked() -> bool {
    let Some(key) = cf_string(SCREEN_LOCKED_KEY) else {
        return false;
    };
    // SAFETY: `CGSessionCopyCurrentDictionary` returns a +1 CFDictionary or null (e.g. headless).
    let Some(dict) = Cf::owned(unsafe { CGSessionCopyCurrentDictionary() }) else {
        return false;
    };
    // SAFETY: `dict` is a live CFDictionary and `key` is a live CFString.
    let value = unsafe { CFDictionaryGetValue(dict.as_ptr(), key.as_ptr()) };
    if value.is_null() {
        return false;
    }
    // SAFETY: `value` is a live CoreFoundation object borrowed from `dict`.
    unsafe { CFGetTypeID(value) == CFBooleanGetTypeID() && CFBooleanGetValue(value) != 0 }
}

/// Reads the full power state natively with zero subprocess forks.
pub(super) fn read_snapshot() -> PowerSnapshot {
    PowerSnapshot {
        locked: read_screen_locked(),
        on_battery: read_on_battery(),
        low_power: read_low_power_mode(),
    }
}

type Sink = Arc<dyn Fn(PowerSnapshot) + Send + Sync>;

struct SharedState {
    tracker: Mutex<PowerStateTracker>,
    sink: Sink,
    stopped: AtomicBool,
}

impl SharedState {
    fn new(initial: PowerSnapshot, sink: Sink) -> Self {
        Self {
            tracker: Mutex::new(PowerStateTracker::new(initial)),
            sink,
            stopped: AtomicBool::new(false),
        }
    }

    fn emit_initial(&self) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let snapshot = match self.tracker.lock() {
            Ok(mut guard) => guard.take_initial(),
            Err(poisoned) => poisoned.into_inner().take_initial(),
        };
        if let Some(snapshot) = snapshot {
            (self.sink)(snapshot);
        }
    }

    fn update(&self, apply: impl FnOnce(&mut PowerStateTracker) -> Option<PowerSnapshot>) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let changed = match self.tracker.lock() {
            Ok(mut guard) => apply(&mut guard),
            Err(poisoned) => apply(&mut poisoned.into_inner()),
        };
        if let Some(snapshot) = changed {
            (self.sink)(snapshot);
        }
    }
}

extern "C" fn stop_source_perform(_info: *mut c_void) {
    // SAFETY: invoked on the dedicated observer thread's active `CFRunLoop`.
    unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
}

extern "C" fn power_source_callback(context: *mut c_void) {
    if context.is_null() {
        return;
    }
    // SAFETY: `context` points to the `SharedState` kept alive by the observer thread until after
    // `CFRunLoopRun()` returns and this source is invalidated.
    let shared = unsafe { &*(context as *const SharedState) };
    let on_battery = read_on_battery();
    shared.update(|tracker| tracker.set_on_battery(on_battery));
}

extern "C" fn screen_lock_callback(
    _center: CFNotificationCenterRef,
    observer: *mut c_void,
    name: CFStringRef,
    _object: *const c_void,
    _user_info: CFDictionaryRef,
) {
    if observer.is_null() || name.is_null() {
        return;
    }
    // SAFETY: `observer` points to `SharedState` kept alive until after
    // `CFNotificationCenterRemoveEveryObserver` completes.
    let shared = unsafe { &*(observer as *const SharedState) };
    let locked = if cf_string(SCREEN_LOCKED_NOTIFICATION)
        .as_ref()
        .is_some_and(|expected| cf_string_equals(name, expected))
    {
        true
    } else if cf_string(SCREEN_UNLOCKED_NOTIFICATION)
        .as_ref()
        .is_some_and(|expected| cf_string_equals(name, expected))
    {
        false
    } else {
        read_screen_locked()
    };
    shared.update(|tracker| tracker.set_locked(locked));
}

struct LowPowerObserver {
    token: Retained<AnyObject>,
}

impl LowPowerObserver {
    fn register(shared: Arc<SharedState>) -> Option<Self> {
        let cls = AnyClass::get(c"NSNotificationCenter")?;
        let name = NSString::from_str(LOW_POWER_NOTIFICATION);
        let block = RcBlock::new(move |_notification: NonNull<AnyObject>| {
            let low_power = read_low_power_mode();
            shared.update(|tracker| tracker.set_low_power(low_power));
        });
        // SAFETY: `[NSNotificationCenter defaultCenter]` is thread-safe and returns a live
        // singleton; `addObserverForName:object:queue:usingBlock:` copies the block and returns an
        // opaque observer token retained into `Retained<AnyObject>`.
        let token: Option<Retained<AnyObject>> = unsafe {
            let center: *const AnyObject = msg_send![cls, defaultCenter];
            if center.is_null() {
                return None;
            }
            msg_send![
                center,
                addObserverForName: &*name,
                object: ptr::null::<AnyObject>(),
                queue: ptr::null::<AnyObject>(),
                usingBlock: &*block
            ]
        };
        token.map(|token| Self { token })
    }
}

impl Drop for LowPowerObserver {
    fn drop(&mut self) {
        let Some(cls) = AnyClass::get(c"NSNotificationCenter") else {
            return;
        };
        // SAFETY: `self.token` is the observer returned by `addObserverForName:...` on the default
        // notification center; removing it prevents further callbacks before `self.token` drops.
        unsafe {
            let center: *const AnyObject = msg_send![cls, defaultCenter];
            if !center.is_null() {
                let (): () = msg_send![center, removeObserver: &*self.token];
            }
        }
    }
}

/// Active macOS native power monitor backed by a dedicated `CFRunLoop` thread.
pub(super) struct MacosMonitor {
    shared: Arc<SharedState>,
    stopper: Option<RunLoopStopper>,
    thread: Option<JoinHandle<()>>,
}

impl MacosMonitor {
    pub(super) fn start(sink: Sink) -> Self {
        let initial = read_snapshot();
        let shared = Arc::new(SharedState::new(initial, sink));
        let worker_shared = Arc::clone(&shared);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Option<RunLoopStopper>>(1);

        let thread = thread::Builder::new()
            .name("orbyn-power-monitor".into())
            .spawn(move || run_observer_loop(worker_shared, ready_tx))
            .ok();

        let stopper = ready_rx.recv().ok().flatten();
        Self {
            shared,
            stopper,
            thread,
        }
    }

    pub(super) fn stop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        if let Some(stopper) = self.stopper.take() {
            stopper.signal_stop();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MacosMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

fn create_stop_source() -> Option<Cf> {
    let mut ctx = CFRunLoopSourceContext {
        version: 0,
        info: ptr::null_mut(),
        retain: None,
        release: None,
        copy_description: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: Some(stop_source_perform),
    };
    // SAFETY: `ctx` is initialized for version 0 with a valid `perform` function pointer and
    // no owned `info` pointer. Returns a +1 `CFRunLoopSourceRef` or null.
    let source = unsafe { CFRunLoopSourceCreate(ptr::null(), 0, &mut ctx) };
    Cf::owned(source.cast_const())
}

fn create_power_source_runloop_source(context: *mut c_void) -> Option<Cf> {
    // Prefer `IOPSCreateLimitedPowerNotification`, which only fires on AC <-> Battery/UPS changes
    // rather than every battery percentage tick, falling back to the general notification source.
    // SAFETY: `power_source_callback` has the required C ABI and `context` stays valid until this
    // source is removed and invalidated.
    let limited = unsafe { IOPSCreateLimitedPowerNotification(power_source_callback, context) };
    if let Some(source) = Cf::owned(limited.cast_const()) {
        return Some(source);
    }
    // SAFETY: same lifetime guarantee as above.
    let general = unsafe { IOPSNotificationCreateRunLoopSource(power_source_callback, context) };
    Cf::owned(general.cast_const())
}

fn run_observer_loop(shared: Arc<SharedState>, ready_tx: mpsc::SyncSender<Option<RunLoopStopper>>) {
    // SAFETY: `CFRunLoopGetCurrent` always returns the current thread's run loop.
    let run_loop = unsafe { CFRunLoopGetCurrent() };
    let Some(stop_source) = create_stop_source() else {
        let _ = ready_tx.send(None);
        return;
    };

    // SAFETY: `run_loop`, `stop_source`, and `kCFRunLoopDefaultMode` are valid CoreFoundation
    // objects. Attaching `stop_source` keeps `CFRunLoopRun()` alive and makes `stop()` race-free.
    unsafe {
        CFRunLoopAddSource(
            run_loop,
            stop_source.as_ptr().cast_mut(),
            kCFRunLoopDefaultMode,
        );
    }

    let context_ptr = Arc::as_ptr(&shared).cast_mut().cast::<c_void>();
    let power_source = create_power_source_runloop_source(context_ptr);
    if let Some(ref source) = power_source {
        // SAFETY: `source` is a valid `CFRunLoopSourceRef` attached to this thread's run loop.
        unsafe {
            CFRunLoopAddSource(run_loop, source.as_ptr().cast_mut(), kCFRunLoopDefaultMode);
        }
    }

    // SAFETY: `CFNotificationCenterGetDistributedCenter` returns the process's distributed center.
    let distributed_center = unsafe { CFNotificationCenterGetDistributedCenter() };
    let locked_name = cf_string(SCREEN_LOCKED_NOTIFICATION);
    let unlocked_name = cf_string(SCREEN_UNLOCKED_NOTIFICATION);
    if !distributed_center.is_null() {
        for name in [&locked_name, &unlocked_name].into_iter().flatten() {
            // SAFETY: `distributed_center`, `context_ptr`, and `name` are live; observers are
            // removed via `CFNotificationCenterRemoveEveryObserver` before `shared` drops.
            unsafe {
                CFNotificationCenterAddObserver(
                    distributed_center,
                    context_ptr.cast_const(),
                    screen_lock_callback,
                    name.as_ptr(),
                    ptr::null(),
                    CF_NOTIFICATION_DELIVER_IMMEDIATELY,
                );
            }
        }
    }

    let _low_power_observer = LowPowerObserver::register(Arc::clone(&shared));

    // Deliver the initial native reading once all observers are attached.
    shared.emit_initial();

    let stopper = Cf::retained(run_loop.cast_const()).and_then(|retained_rl| {
        Cf::retained(stop_source.as_ptr()).map(|retained_src| {
            let rl_ptr = retained_rl.as_ptr().cast_mut();
            let src_ptr = retained_src.as_ptr().cast_mut();
            std::mem::forget(retained_rl);
            std::mem::forget(retained_src);
            RunLoopStopper {
                run_loop: rl_ptr,
                stop_source: src_ptr,
            }
        })
    });

    let _ = ready_tx.send(stopper);

    if !shared.stopped.load(Ordering::Acquire) {
        // SAFETY: runs this thread's `CFRunLoop` until `CFRunLoopStop` is called.
        unsafe { CFRunLoopRun() };
    }

    // Clean teardown: detach and invalidate every observer before `shared` can drop.
    drop(_low_power_observer);
    if !distributed_center.is_null() {
        // SAFETY: removes both screen lock/unlock observers registered above.
        unsafe {
            CFNotificationCenterRemoveEveryObserver(distributed_center, context_ptr.cast_const());
        }
    }
    if let Some(source) = power_source {
        // SAFETY: `source` was attached to `run_loop` on this thread and `CFRunLoopRun()` has
        // returned, so no further callbacks can fire.
        unsafe {
            CFRunLoopRemoveSource(run_loop, source.as_ptr().cast_mut(), kCFRunLoopDefaultMode);
            CFRunLoopSourceInvalidate(source.as_ptr().cast_mut());
        }
    }
    // SAFETY: detaches and invalidates `stop_source` on this thread after the run loop exits.
    unsafe {
        CFRunLoopRemoveSource(
            run_loop,
            stop_source.as_ptr().cast_mut(),
            kCFRunLoopDefaultMode,
        );
        CFRunLoopSourceInvalidate(stop_source.as_ptr().cast_mut());
    }
}
