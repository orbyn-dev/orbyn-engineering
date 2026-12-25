//! macOS TCC status checks, consent prompts, and code-signing inspection for Computer Use.

use super::permissions_guide::PermissionPane;
use block2::RcBlock;
use objc2::msg_send;
use objc2::runtime::{AnyClass, Bool};
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

type Boolean = u8;
type CFTypeRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFAllocatorRef = *const c_void;

/// `AVAuthorizationStatus` values in AVFoundation.
const AV_AUTHORIZATION_STATUS_NOT_DETERMINED: isize = 0;
const AV_AUTHORIZATION_STATUS_AUTHORIZED: isize = 3;

/// `kSecCSSigningInformation` flag for `SecCodeCopySigningInformation`.
const K_SEC_CS_SIGNING_INFORMATION: u32 = 2;
/// `kSecCodeSignatureAdhoc` bit in `kSecCodeInfoFlags`.
const K_SEC_CODE_SIGNATURE_ADHOC: u64 = 0x0002;
/// `kCFNumberSInt64Type` in CoreFoundation.
const K_CF_NUMBER_SINT64_TYPE: i32 = 4;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, the_type: i32, value_ptr: *mut c_void) -> Boolean;
    fn CFRelease(cf: CFTypeRef);
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: CFTypeRef;
    fn AXIsProcessTrusted() -> Boolean;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> Boolean;
    fn CGRequestScreenCaptureAccess() -> Boolean;
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecCodeInfoFlags: CFTypeRef;
    fn SecCodeCopySelf(flags: u32, self_code: *mut CFTypeRef) -> i32;
    fn SecCodeCopySigningInformation(
        code: CFTypeRef,
        flags: u32,
        information: *mut CFDictionaryRef,
    ) -> i32;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

fn microphone_authorization_status() -> Option<isize> {
    let cls = AnyClass::get(c"AVCaptureDevice")?;
    let media_type = NSString::from_str("soun");
    // SAFETY: `AVCaptureDevice` is a standard AVFoundation class and
    // `+authorizationStatusForMediaType:` takes an `NSString *` and returns `NSInteger`.
    let status: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*media_type] };
    Some(status)
}

fn microphone_granted() -> bool {
    microphone_authorization_status() == Some(AV_AUTHORIZATION_STATUS_AUTHORIZED)
}

fn request_accessibility_prompt() {
    // SAFETY: `kAXTrustedCheckOptionPrompt` and `kCFBooleanTrue` are immortal CoreFoundation
    // constants; `CFDictionaryCreate` builds a temporary 1-entry dictionary which is passed
    // to `AXIsProcessTrustedWithOptions` and released immediately afterwards.
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let dict = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast(),
        );
        if !dict.is_null() {
            let _ = AXIsProcessTrustedWithOptions(dict);
            CFRelease(dict);
        }
    }
}

fn request_screen_recording_access() {
    // SAFETY: takes no arguments, touches no memory, and asks macOS to register this process
    // in System Settings -> Screen Recording and show the consent prompt when appropriate.
    unsafe {
        let _ = CGRequestScreenCaptureAccess();
    }
}

fn request_microphone_access() {
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
        return;
    };
    let media_type = NSString::from_str("soun");
    let handler = RcBlock::new(|_granted: Bool| {});
    // SAFETY: `AVCaptureDevice` is a standard AVFoundation class and
    // `+requestAccessForMediaType:completionHandler:` takes an `NSString *` and
    // a `void (^)(BOOL)` block (which AVFoundation copies asynchronously).
    let _: () = unsafe {
        msg_send![cls, requestAccessForMediaType: &*media_type, completionHandler: &*handler]
    };
}

fn open_settings_url(url: &str) -> Result<(), String> {
    let mut command = Command::new("/usr/bin/open");
    crate::child_env::for_tool(&mut command);
    let status = command
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("Failed to open System Settings: {error}"))?;
    if !status.success() {
        return Err(format!(
            "System Settings open command exited with status {status}"
        ));
    }
    Ok(())
}

pub fn is_granted(pane: PermissionPane) -> bool {
    match pane {
        // SAFETY: takes no arguments and only reads the Accessibility grant.
        PermissionPane::Accessibility => unsafe { AXIsProcessTrusted() != 0 },
        // SAFETY: takes no arguments and only reads the Screen Recording grant.
        PermissionPane::ScreenRecording => unsafe { CGPreflightScreenCaptureAccess() != 0 },
        PermissionPane::Microphone => microphone_granted(),
    }
}

pub fn open_pane(pane: PermissionPane) -> Result<(), String> {
    match pane {
        PermissionPane::Accessibility => {
            request_accessibility_prompt();
            open_settings_url(pane.settings_url())
        }
        PermissionPane::ScreenRecording => {
            request_screen_recording_access();
            open_settings_url(pane.settings_url())
        }
        PermissionPane::Microphone => {
            if microphone_authorization_status() == Some(AV_AUTHORIZATION_STATUS_NOT_DETERMINED) {
                request_microphone_access();
                return Ok(());
            }
            open_settings_url(pane.settings_url())
        }
    }
}

pub const fn screen_recording_requires_relaunch(granted: bool) -> Option<bool> {
    Some(!granted)
}

pub fn ad_hoc_signed() -> Option<bool> {
    static AD_HOC: OnceLock<bool> = OnceLock::new();
    Some(*AD_HOC.get_or_init(|| {
        // SAFETY: `SecCodeCopySelf` and `SecCodeCopySigningInformation` write retained CF
        // objects on success (status == 0), which are released before returning.
        unsafe {
            let mut code: CFTypeRef = std::ptr::null();
            if SecCodeCopySelf(0, &raw mut code) != 0 || code.is_null() {
                return false;
            }
            let mut info: CFDictionaryRef = std::ptr::null();
            let info_status =
                SecCodeCopySigningInformation(code, K_SEC_CS_SIGNING_INFORMATION, &raw mut info);
            let is_ad_hoc = if info_status == 0 && !info.is_null() {
                let value = CFDictionaryGetValue(info, kSecCodeInfoFlags);
                let mut flags: i64 = 0;
                let ok = !value.is_null()
                    && CFNumberGetValue(value, K_CF_NUMBER_SINT64_TYPE, (&raw mut flags).cast())
                        != 0;
                CFRelease(info);
                ok && ((flags as u64) & K_SEC_CODE_SIGNATURE_ADHOC) != 0
            } else {
                false
            };
            CFRelease(code);
            is_ad_hoc
        }
    }))
}
