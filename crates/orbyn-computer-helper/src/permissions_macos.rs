//! macOS TCC status checks, consent prompts, bundle identity, and code-signing inspection
//! for the privileged `orbyn-computer-use` helper process.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use block2::RcBlock;
use objc2::msg_send;
use objc2::runtime::{AnyClass, Bool};
use objc2_foundation::{NSBundle, NSString};
use orbyn_computer::HelperPermissionPane;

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
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFNumberGetTypeID() -> usize;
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
    // constants; `CFDictionaryCreate` builds a temporary 1-entry dictionary passed to
    // `AXIsProcessTrustedWithOptions` and released immediately afterwards.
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

fn has_microphone_usage_description() -> bool {
    let bundle = NSBundle::mainBundle();
    let key = NSString::from_str("NSMicrophoneUsageDescription");
    bundle.objectForInfoDictionaryKey(&key).is_some()
}

fn open_settings_url(url: &str) -> Result<(), String> {
    let mut command = Command::new("/usr/bin/open");
    orbyn_host::child_env::for_tool(&mut command);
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

/// Checks whether the current helper process holds the given macOS TCC grant.
pub fn is_granted(pane: HelperPermissionPane) -> bool {
    match pane {
        // SAFETY: takes no arguments and only reads the Accessibility grant.
        HelperPermissionPane::Accessibility => unsafe { AXIsProcessTrusted() != 0 },
        // SAFETY: takes no arguments and only reads the Screen Recording grant.
        HelperPermissionPane::ScreenRecording => unsafe { CGPreflightScreenCaptureAccess() != 0 },
        HelperPermissionPane::Microphone => microphone_granted(),
    }
}

/// Triggers the native OS consent prompt (where applicable) and opens the matching Settings pane.
pub fn open_pane(pane: HelperPermissionPane) -> Result<(), String> {
    match pane {
        HelperPermissionPane::Accessibility => {
            request_accessibility_prompt();
            open_settings_url(pane.settings_url())
        }
        HelperPermissionPane::ScreenRecording => {
            request_screen_recording_access();
            open_settings_url(pane.settings_url())
        }
        HelperPermissionPane::Microphone => {
            if microphone_authorization_status() == Some(AV_AUTHORIZATION_STATUS_NOT_DETERMINED)
                && has_microphone_usage_description()
            {
                request_microphone_access();
                return Ok(());
            }
            open_settings_url(pane.settings_url())
        }
    }
}

/// Reports whether Screen Recording requires relaunching the helper once granted.
pub const fn screen_recording_requires_relaunch(granted: bool) -> Option<bool> {
    Some(!granted)
}

/// Inspects the current helper's code signature to report whether it is ad-hoc signed.
///
/// Only caches a result when the Security framework query succeeds.
pub fn ad_hoc_signed() -> Option<bool> {
    static AD_HOC: OnceLock<bool> = OnceLock::new();
    if let Some(&cached) = AD_HOC.get() {
        return Some(cached);
    }
    // SAFETY: `SecCodeCopySelf` and `SecCodeCopySigningInformation` write retained CF
    // objects on success (status == 0), which are released before returning.
    let probed = unsafe {
        let mut code: CFTypeRef = std::ptr::null();
        if SecCodeCopySelf(0, &raw mut code) != 0 || code.is_null() {
            return None;
        }
        let mut info: CFDictionaryRef = std::ptr::null();
        let info_status =
            SecCodeCopySigningInformation(code, K_SEC_CS_SIGNING_INFORMATION, &raw mut info);
        let result = if info_status == 0 && !info.is_null() {
            let value = CFDictionaryGetValue(info, kSecCodeInfoFlags);
            let mut flags: i64 = 0;
            let ok = !value.is_null()
                && CFGetTypeID(value) == CFNumberGetTypeID()
                && CFNumberGetValue(value, K_CF_NUMBER_SINT64_TYPE, (&raw mut flags).cast()) != 0;
            CFRelease(info);
            ok.then_some(((flags as u64) & K_SEC_CODE_SIGNATURE_ADHOC) != 0)
        } else {
            None
        };
        CFRelease(code);
        result
    };
    if let Some(value) = probed {
        let _ = AD_HOC.set(value);
    }
    probed
}

/// Returns `(bundle_id, bundle_path)` from `NSBundle.mainBundle`.
pub fn bundle_info() -> (Option<String>, Option<String>) {
    let bundle = NSBundle::mainBundle();
    let bundle_id = bundle.bundleIdentifier().map(|s| s.to_string());
    let bundle_path = Some(bundle.bundlePath().to_string()).filter(|p| !p.is_empty());
    (bundle_id, bundle_path)
}
