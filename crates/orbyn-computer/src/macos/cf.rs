//! Safe CoreFoundation RAII wrapper, type conversions, and non-prompting macOS permission probes.

use std::ffi::c_void;

use objc2::encode::{Encode, Encoding, RefEncode};

use crate::types::{PermissionDiagnostics, PermissionStatus, Rect};

pub type CFTypeRef = *const c_void;
pub type CFIndex = isize;
pub type CFTypeID = usize;
pub type CFStringRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
/// C `Boolean` is `unsigned char`, not Rust's `bool`.
pub type Boolean = u8;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CFRange {
    pub location: CFIndex,
    pub length: CFIndex,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

// SAFETY: `CGPoint` is `#[repr(C)]` with two `f64` fields matching Apple's `CGPoint` on 64-bit macOS.
unsafe impl Encode for CGPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

// SAFETY: `CGPoint` has valid Objective-C pointer encoding.
unsafe impl RefEncode for CGPoint {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

// SAFETY: `CGSize` is `#[repr(C)]` with two `f64` fields matching Apple's `CGSize` on 64-bit macOS.
unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

// SAFETY: `CGSize` has valid Objective-C pointer encoding.
unsafe impl RefEncode for CGSize {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

// SAFETY: `CGRect` is `#[repr(C)]` with `CGPoint` and `CGSize` matching Apple's `CGRect` on 64-bit macOS.
unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

// SAFETY: `CGRect` has valid Objective-C pointer encoding.
unsafe impl RefEncode for CGRect {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

const UTF8_ENCODING: u32 = 0x0800_0100;
const MAX_STRING_UTF16: usize = 32_768;
const CF_NUMBER_SINT64: CFIndex = 4;
const AX_VALUE_CGPOINT_TYPE: u32 = 1;
const AX_VALUE_CGSIZE_TYPE: u32 = 2;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(value: CFTypeRef);
    fn CFRetain(value: CFTypeRef) -> CFTypeRef;
    fn CFGetTypeID(value: CFTypeRef) -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFStringGetLength(string: CFStringRef) -> CFIndex;
    fn CFStringGetBytes(
        string: CFStringRef,
        range: CFRange,
        encoding: u32,
        loss_byte: u8,
        is_external: u8,
        buffer: *mut u8,
        max_len: CFIndex,
        used: *mut CFIndex,
    ) -> CFIndex;
    fn CFStringCreateWithBytes(
        alloc: CFTypeRef,
        bytes: *const u8,
        len: CFIndex,
        encoding: u32,
        is_external: u8,
    ) -> CFStringRef;
    fn CFNumberGetTypeID() -> CFTypeID;
    fn CFNumberGetValue(number: CFTypeRef, number_type: CFIndex, value: *mut c_void) -> Boolean;
    #[cfg(test)]
    fn CFNumberCreate(
        alloc: CFTypeRef,
        number_type: CFIndex,
        value_ptr: *const c_void,
    ) -> CFTypeRef;
    fn CFBooleanGetTypeID() -> CFTypeID;
    fn CFBooleanGetValue(boolean: CFTypeRef) -> Boolean;
    static kCFBooleanTrue: CFTypeRef;
    static kCFBooleanFalse: CFTypeRef;
    fn CFArrayGetTypeID() -> CFTypeID;
    fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: CFIndex) -> CFTypeRef;
    fn CFDictionaryGetTypeID() -> CFTypeID;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> Boolean;
    fn CGPreflightListenEventAccess() -> Boolean;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect) -> Boolean;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> Boolean;
    fn AXValueGetTypeID() -> CFTypeID;
    fn AXValueGetType(value: CFTypeRef) -> u32;
    fn AXValueGetValue(value: CFTypeRef, value_type: u32, value_ptr: *mut c_void) -> Boolean;
    #[cfg(test)]
    fn AXValueCreate(value_type: u32, value_ptr: *const c_void) -> CFTypeRef;
}

/// Owned CoreFoundation object holding a single non-null +1 retain count.
/// Intentionally `!Send` and `!Sync` so raw CF handles never cross `.await` points.
pub struct Cf(CFTypeRef);

impl Cf {
    /// Wraps a newly created or copied +1 CoreFoundation reference, returning `None` if null.
    pub fn owned(value: CFTypeRef) -> Option<Self> {
        if value.is_null() {
            return None;
        }
        Some(Self(value))
    }

    /// Retains a borrowed, non-null CoreFoundation reference and takes ownership of the new +1.
    pub fn retained(value: CFTypeRef) -> Option<Self> {
        if value.is_null() {
            return None;
        }
        // SAFETY: `value` is a live non-null CoreFoundation reference; `CFRetain` increments its
        // retain count and returns the same pointer.
        let retained = unsafe { CFRetain(value) };
        Self::owned(retained)
    }

    pub fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for Cf {
    fn drop(&mut self) {
        // SAFETY: `self.0` is non-null and holds the single +1 reference owned by this wrapper.
        unsafe {
            CFRelease(self.0);
        }
    }
}

impl Clone for Cf {
    fn clone(&self) -> Self {
        // SAFETY: `self.0` is a live non-null CoreFoundation reference; `CFRetain` returns a +1 ref.
        Self(unsafe { CFRetain(self.0) })
    }
}

/// Creates a `CFString` from a UTF-8 slice.
pub fn cf_string(text: &str) -> Option<Cf> {
    let length = CFIndex::try_from(text.len()).ok()?;
    // SAFETY: `text.as_ptr()` is valid for `length` UTF-8 bytes; null allocator selects default.
    let created = unsafe {
        CFStringCreateWithBytes(std::ptr::null(), text.as_ptr(), length, UTF8_ENCODING, 0)
    };
    Cf::owned(created)
}

/// Converts a `CFString` into a Rust `String`, capping at `MAX_STRING_UTF16` UTF-16 code units.
pub fn cf_to_string(value: &Cf) -> Option<String> {
    // SAFETY: `value.0` is a live non-null CoreFoundation object.
    if unsafe { CFGetTypeID(value.0) } != unsafe { CFStringGetTypeID() } {
        return None;
    }
    // SAFETY: type check above confirms `value.0` is a `CFString`.
    let units = unsafe { CFStringGetLength(value.0) };
    if units < 0 {
        return None;
    }
    if units == 0 {
        return Some(String::new());
    }
    let length = usize::try_from(units).ok()?.min(MAX_STRING_UTF16);
    let capacity = length.saturating_mul(3).saturating_add(4);
    let mut buffer = vec![0_u8; capacity];
    let range = CFRange {
        location: 0,
        length: CFIndex::try_from(length).ok()?,
    };
    let max_len = CFIndex::try_from(capacity).ok()?;
    let mut used: CFIndex = 0;
    // SAFETY: `value.0` is a `CFString`, `range` is within its UTF-16 length, and `buffer` has
    // `max_len` writable bytes.
    let converted = unsafe {
        CFStringGetBytes(
            value.0,
            range,
            UTF8_ENCODING,
            0,
            0,
            buffer.as_mut_ptr(),
            max_len,
            &mut used,
        )
    };
    if converted <= 0 || used < 0 {
        return None;
    }
    let used = usize::try_from(used).ok()?;
    Some(String::from_utf8_lossy(buffer.get(..used)?).into_owned())
}

/// Extracts a signed 64-bit integer from a `CFNumber`.
pub fn cf_to_i64(value: &Cf) -> Option<i64> {
    // SAFETY: `value.0` is a live non-null CoreFoundation object.
    if unsafe { CFGetTypeID(value.0) } != unsafe { CFNumberGetTypeID() } {
        return None;
    }
    let mut out: i64 = 0;
    // SAFETY: `value.0` is a `CFNumber` and `out` is a valid `i64` out-pointer for `CF_NUMBER_SINT64`.
    let ok = unsafe { CFNumberGetValue(value.0, CF_NUMBER_SINT64, (&mut out as *mut i64).cast()) };
    (ok != 0).then_some(out)
}

/// Extracts a boolean from a `CFBoolean` or a numeric `CFNumber` (non-zero = `true`).
pub fn cf_to_bool(value: &Cf) -> Option<bool> {
    // SAFETY: `value.0` is a live non-null CoreFoundation object.
    let tid = unsafe { CFGetTypeID(value.0) };
    // SAFETY: `CFBooleanGetTypeID` takes no arguments and returns a static type ID.
    if tid == unsafe { CFBooleanGetTypeID() } {
        // SAFETY: type check above confirms `value.0` is a `CFBoolean`.
        return Some(unsafe { CFBooleanGetValue(value.0) } != 0);
    }
    cf_to_i64(value).map(|n| n != 0)
}

/// Returns a retained `kCFBooleanTrue` or `kCFBooleanFalse`.
pub fn cf_bool(flag: bool) -> Option<Cf> {
    // SAFETY: `kCFBooleanTrue` and `kCFBooleanFalse` are immortal CoreFoundation singletons.
    let ptr = unsafe {
        if flag {
            kCFBooleanTrue
        } else {
            kCFBooleanFalse
        }
    };
    Cf::retained(ptr)
}

/// Returns the number of elements in a `CFArray`, or `0` if not an array.
pub fn cf_array_len(array: &Cf) -> usize {
    // SAFETY: `array.0` is a live non-null CoreFoundation object.
    if unsafe { CFGetTypeID(array.0) } != unsafe { CFArrayGetTypeID() } {
        return 0;
    }
    // SAFETY: type check above confirms `array.0` is a `CFArray`.
    let count = unsafe { CFArrayGetCount(array.0) };
    usize::try_from(count).unwrap_or(0)
}

/// Returns a retained element at `index` in a `CFArray`, or `None` if out of bounds.
pub fn cf_array_at(array: &Cf, index: usize) -> Option<Cf> {
    if index >= cf_array_len(array) {
        return None;
    }
    let idx = CFIndex::try_from(index).ok()?;
    // SAFETY: `array.0` is a `CFArray` and `idx` is strictly below its count.
    let borrowed = unsafe { CFArrayGetValueAtIndex(array.0, idx) };
    Cf::retained(borrowed)
}

/// Looks up a string key in a `CFDictionary` and returns a retained copy of its value.
pub fn cf_dict_get(dict: &Cf, key: &str) -> Option<Cf> {
    // SAFETY: `dict.0` is a live non-null CoreFoundation object.
    if unsafe { CFGetTypeID(dict.0) } != unsafe { CFDictionaryGetTypeID() } {
        return None;
    }
    let cf_key = cf_string(key)?;
    // SAFETY: `dict.0` is a `CFDictionary` and `cf_key.0` is a live `CFString`.
    let borrowed = unsafe { CFDictionaryGetValue(dict.0, cf_key.0) };
    Cf::retained(borrowed)
}

/// Converts a CoreGraphics `CGRect` dictionary representation into a [`Rect`].
pub fn cf_dict_to_rect(dict: &Cf) -> Option<Rect> {
    // SAFETY: `dict.0` is a live non-null CoreFoundation object.
    if unsafe { CFGetTypeID(dict.0) } != unsafe { CFDictionaryGetTypeID() } {
        return None;
    }
    let mut cg_rect = CGRect::default();
    // SAFETY: `dict.0` is a `CFDictionary` and `cg_rect` is a valid out-pointer.
    let ok = unsafe { CGRectMakeWithDictionaryRepresentation(dict.0, &mut cg_rect) };
    (ok != 0).then_some(Rect::new(
        cg_rect.origin.x,
        cg_rect.origin.y,
        cg_rect.size.width,
        cg_rect.size.height,
    ))
}

/// Extracts a `(x, y)` point from an `AXValue` holding a `CGPoint`.
pub fn ax_value_to_point(value: &Cf) -> Option<(f64, f64)> {
    // SAFETY: `value.0` is a live non-null CoreFoundation object.
    if unsafe { CFGetTypeID(value.0) } != unsafe { AXValueGetTypeID() } {
        return None;
    }
    // SAFETY: type check above confirms `value.0` is an `AXValue`.
    if unsafe { AXValueGetType(value.0) } != AX_VALUE_CGPOINT_TYPE {
        return None;
    }
    let mut point = CGPoint::default();
    // SAFETY: `value.0` is an `AXValue` of type `CGPoint` and `point` is a valid out-pointer.
    let ok = unsafe {
        AXValueGetValue(
            value.0,
            AX_VALUE_CGPOINT_TYPE,
            (&mut point as *mut CGPoint).cast(),
        )
    };
    (ok != 0).then_some((point.x, point.y))
}

/// Extracts a `(width, height)` size from an `AXValue` holding a `CGSize`.
pub fn ax_value_to_size(value: &Cf) -> Option<(f64, f64)> {
    // SAFETY: `value.0` is a live non-null CoreFoundation object.
    if unsafe { CFGetTypeID(value.0) } != unsafe { AXValueGetTypeID() } {
        return None;
    }
    // SAFETY: type check above confirms `value.0` is an `AXValue`.
    if unsafe { AXValueGetType(value.0) } != AX_VALUE_CGSIZE_TYPE {
        return None;
    }
    let mut size = CGSize::default();
    // SAFETY: `value.0` is an `AXValue` of type `CGSize` and `size` is a valid out-pointer.
    let ok = unsafe {
        AXValueGetValue(
            value.0,
            AX_VALUE_CGSIZE_TYPE,
            (&mut size as *mut CGSize).cast(),
        )
    };
    (ok != 0).then_some((size.width, size.height))
}

/// Non-prompting check for Screen Recording permission.
pub fn screen_recording_granted() -> bool {
    // SAFETY: `CGPreflightScreenCaptureAccess` takes no arguments and never prompts.
    unsafe { CGPreflightScreenCaptureAccess() != 0 }
}

/// Non-prompting check for Accessibility permission.
pub fn accessibility_granted() -> bool {
    // SAFETY: `AXIsProcessTrusted` takes no arguments and never prompts.
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Non-prompting check for Input Monitoring permission.
pub fn input_monitoring_granted() -> bool {
    // SAFETY: `CGPreflightListenEventAccess` takes no arguments and never prompts.
    unsafe { CGPreflightListenEventAccess() != 0 }
}

/// Probes macOS desktop automation permissions without triggering any system prompts.
pub fn probe_permissions() -> PermissionDiagnostics {
    let screen = screen_recording_granted();
    let ax = accessibility_granted();
    let input = input_monitoring_granted();

    let mut notes = vec!["platform: macos".to_string()];
    if !screen {
        notes.push("Grant Screen Recording in System Settings > Privacy & Security".to_string());
    }
    if !ax {
        notes.push("Grant Accessibility in System Settings > Privacy & Security".to_string());
    }
    if !input {
        notes.push("Grant Input Monitoring in System Settings > Privacy & Security".to_string());
    }

    PermissionDiagnostics {
        screen_recording: if screen {
            PermissionStatus::Granted
        } else {
            PermissionStatus::Denied
        },
        accessibility: if ax {
            PermissionStatus::Granted
        } else {
            PermissionStatus::Denied
        },
        input_monitoring: if input {
            PermissionStatus::Granted
        } else {
            PermissionStatus::Denied
        },
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cf_string_roundtrips_ascii_utf8_and_empty() {
        for sample in ["", "hello world", "Orbyn 日本語 🚀"] {
            let cf = cf_string(sample).expect("create CFString");
            assert_eq!(cf_to_string(&cf).as_deref(), Some(sample));
        }
    }

    #[test]
    fn cf_number_i64_roundtrips() {
        for sample in [0_i64, 42, -987_654_321, i64::MAX] {
            // SAFETY: `sample` is a valid stack `i64` for `CF_NUMBER_SINT64`.
            let cf = Cf::owned(unsafe {
                CFNumberCreate(
                    std::ptr::null(),
                    CF_NUMBER_SINT64,
                    (&sample as *const i64).cast(),
                )
            })
            .expect("create CFNumber");
            assert_eq!(cf_to_i64(&cf), Some(sample));
        }
    }

    #[test]
    fn ax_value_point_and_size_roundtrip() {
        let pt = CGPoint {
            x: 123.5,
            y: 456.25,
        };
        // SAFETY: `pt` is a valid stack `CGPoint` matching `AX_VALUE_CGPOINT_TYPE`.
        let cf_pt = Cf::owned(unsafe {
            AXValueCreate(AX_VALUE_CGPOINT_TYPE, (&pt as *const CGPoint).cast())
        })
        .expect("create AXValue CGPoint");
        assert_eq!(ax_value_to_point(&cf_pt), Some((123.5, 456.25)));
        assert_eq!(ax_value_to_size(&cf_pt), None);

        let sz = CGSize {
            width: 800.0,
            height: 600.0,
        };
        // SAFETY: `sz` is a valid stack `CGSize` matching `AX_VALUE_CGSIZE_TYPE`.
        let cf_sz = Cf::owned(unsafe {
            AXValueCreate(AX_VALUE_CGSIZE_TYPE, (&sz as *const CGSize).cast())
        })
        .expect("create AXValue CGSize");
        assert_eq!(ax_value_to_size(&cf_sz), Some((800.0, 600.0)));
        assert_eq!(ax_value_to_point(&cf_sz), None);
    }

    #[test]
    fn probe_permissions_does_not_prompt_and_identifies_macos() {
        let diag = probe_permissions();
        assert!(diag.notes.iter().any(|n| n == "platform: macos"));
    }
}
