//! Minimal CoreFoundation, IOKit, and CoreGraphics FFI bindings for macOS power monitoring.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::ptr;

pub(super) type CFTypeRef = *const c_void;
pub(super) type CFIndex = isize;
pub(super) type CFTypeID = usize;
pub(super) type CFStringRef = *const c_void;
pub(super) type CFArrayRef = *const c_void;
pub(super) type CFDictionaryRef = *const c_void;
pub(super) type CFRunLoopRef = *mut c_void;
pub(super) type CFRunLoopSourceRef = *mut c_void;
pub(super) type CFNotificationCenterRef = *mut c_void;
pub(super) type Boolean = u8;

pub(super) const UTF8_ENCODING: u32 = 0x0800_0100;
pub(super) const CF_NOTIFICATION_DELIVER_IMMEDIATELY: CFIndex = 4;

pub(super) type IOPowerSourceCallback = extern "C" fn(context: *mut c_void);
pub(super) type CFNotificationCallback = extern "C" fn(
    center: CFNotificationCenterRef,
    observer: *mut c_void,
    name: CFStringRef,
    object: *const c_void,
    user_info: CFDictionaryRef,
);
pub(super) type CFRunLoopPerformCallback = extern "C" fn(info: *mut c_void);

#[repr(C)]
pub(super) struct CFRunLoopSourceContext {
    pub(super) version: CFIndex,
    pub(super) info: *mut c_void,
    pub(super) retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    pub(super) release: Option<extern "C" fn(*const c_void)>,
    pub(super) copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
    pub(super) equal: Option<extern "C" fn(*const c_void, *const c_void) -> Boolean>,
    pub(super) hash: Option<extern "C" fn(*const c_void) -> usize>,
    pub(super) schedule: Option<extern "C" fn(*mut c_void, CFRunLoopRef, CFStringRef)>,
    pub(super) cancel: Option<extern "C" fn(*mut c_void, CFRunLoopRef, CFStringRef)>,
    pub(super) perform: Option<CFRunLoopPerformCallback>,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub(super) static kCFRunLoopDefaultMode: CFStringRef;

    pub(super) fn CFRelease(value: CFTypeRef);
    pub(super) fn CFRetain(value: CFTypeRef) -> CFTypeRef;
    pub(super) fn CFGetTypeID(value: CFTypeRef) -> CFTypeID;
    pub(super) fn CFStringGetTypeID() -> CFTypeID;
    pub(super) fn CFBooleanGetTypeID() -> CFTypeID;
    pub(super) fn CFBooleanGetValue(boolean: CFTypeRef) -> Boolean;
    pub(super) fn CFEqual(cf1: CFTypeRef, cf2: CFTypeRef) -> Boolean;
    pub(super) fn CFStringCreateWithBytes(
        alloc: CFTypeRef,
        bytes: *const u8,
        len: CFIndex,
        encoding: u32,
        is_external: Boolean,
    ) -> CFStringRef;
    pub(super) fn CFDictionaryGetValue(dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    pub(super) fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    pub(super) fn CFArrayGetValueAtIndex(array: CFArrayRef, index: CFIndex) -> CFTypeRef;

    pub(super) fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub(super) fn CFRunLoopRun();
    pub(super) fn CFRunLoopStop(rl: CFRunLoopRef);
    pub(super) fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    pub(super) fn CFRunLoopAddSource(
        rl: CFRunLoopRef,
        source: CFRunLoopSourceRef,
        mode: CFStringRef,
    );
    pub(super) fn CFRunLoopRemoveSource(
        rl: CFRunLoopRef,
        source: CFRunLoopSourceRef,
        mode: CFStringRef,
    );
    pub(super) fn CFRunLoopSourceCreate(
        allocator: CFTypeRef,
        order: CFIndex,
        context: *mut CFRunLoopSourceContext,
    ) -> CFRunLoopSourceRef;
    pub(super) fn CFRunLoopSourceSignal(source: CFRunLoopSourceRef);
    pub(super) fn CFRunLoopSourceInvalidate(source: CFRunLoopSourceRef);

    pub(super) fn CFNotificationCenterGetDistributedCenter() -> CFNotificationCenterRef;
    pub(super) fn CFNotificationCenterAddObserver(
        center: CFNotificationCenterRef,
        observer: *const c_void,
        callback: CFNotificationCallback,
        name: CFStringRef,
        object: *const c_void,
        suspension_behavior: CFIndex,
    );
    pub(super) fn CFNotificationCenterRemoveEveryObserver(
        center: CFNotificationCenterRef,
        observer: *const c_void,
    );
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    pub(super) fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    pub(super) fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
    pub(super) fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFDictionaryRef;
    pub(super) fn IOPSGetProvidingPowerSourceType(snapshot: CFTypeRef) -> CFStringRef;
    pub(super) fn IOPSCreateLimitedPowerNotification(
        callback: IOPowerSourceCallback,
        context: *mut c_void,
    ) -> CFRunLoopSourceRef;
    pub(super) fn IOPSNotificationCreateRunLoopSource(
        callback: IOPowerSourceCallback,
        context: *mut c_void,
    ) -> CFRunLoopSourceRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub(super) fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
}

/// Owned CoreFoundation reference that releases its +1 retain count on drop.
pub(super) struct Cf(CFTypeRef);

impl Cf {
    pub(super) fn owned(value: CFTypeRef) -> Option<Self> {
        if value.is_null() {
            None
        } else {
            Some(Self(value))
        }
    }

    pub(super) fn retained(value: CFTypeRef) -> Option<Self> {
        if value.is_null() {
            return None;
        }
        // SAFETY: `value` is a live non-null CoreFoundation object, so `CFRetain` increments its
        // reference count and returns the same pointer.
        Self::owned(unsafe { CFRetain(value) })
    }

    pub(super) fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for Cf {
    fn drop(&mut self) {
        // SAFETY: `self.0` is non-null and holds the +1 reference owned by this wrapper.
        unsafe { CFRelease(self.0) };
    }
}

/// Creates a +1 owned `CFString` from a UTF-8 Rust string slice.
pub(super) fn cf_string(text: &str) -> Option<Cf> {
    let len = CFIndex::try_from(text.len()).ok()?;
    // SAFETY: `text` is a valid UTF-8 byte slice of length `len`; null allocator selects default.
    Cf::owned(unsafe { CFStringCreateWithBytes(ptr::null(), text.as_ptr(), len, UTF8_ENCODING, 0) })
}

/// Returns true when `value` is a non-null `CFString` equal to `expected`.
pub(super) fn cf_string_equals(value: CFTypeRef, expected: &Cf) -> bool {
    if value.is_null() {
        return false;
    }
    // SAFETY: `value` and `expected` are live non-null CoreFoundation objects.
    unsafe { CFGetTypeID(value) == CFStringGetTypeID() && CFEqual(value, expected.as_ptr()) != 0 }
}
