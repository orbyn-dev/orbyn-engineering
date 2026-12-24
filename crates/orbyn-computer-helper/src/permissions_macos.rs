//! macOS TCC status checks, consent prompts, bundle identity, and code-signing inspection
//! for the privileged `orbyn-computer-use` helper process.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2_foundation::NSBundle;
use orbyn_computer::HelperPermissionPane;

type Boolean = u8;
type CFTypeRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFAllocatorRef = *const c_void;

/// `kSecCSSigningInformation` flag for `SecCodeCopySigningInformation`.
const K_SEC_CS_SIGNING_INFORMATION: u32 = 2;
/// `kSecCodeSignatureAdhoc` bit in `kSecCodeInfoFlags`.
const K_SEC_CODE_SIGNATURE_ADHOC: u64 = 0x0002;
/// `kCFNumberSInt64Type` in CoreFoundation.
const K_CF_NUMBER_SINT64_TYPE: i32 = 4;

/// Tracks whether the user has triggered the Screen Recording prompt/pane in this helper process.
/// macOS caches per-process Screen Recording denial until restart, so the relaunch hint only
/// applies after Screen Recording has been requested while still ungranted.
static SCREEN_RECORDING_REQUESTED: AtomicBool = AtomicBool::new(false);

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
    SCREEN_RECORDING_REQUESTED.store(true, Ordering::Release);
    // SAFETY: takes no arguments, touches no memory, and asks macOS to register this process
    // in System Settings -> Screen Recording and show the consent prompt when appropriate.
    unsafe {
        let _ = CGRequestScreenCaptureAccess();
    }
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
///
/// `Orbyn Computer Use.app` never records audio (`audio-input` entitlement is forbidden),
/// so `Microphone` always reports `false` without querying AVFoundation.
pub fn is_granted(pane: HelperPermissionPane) -> bool {
    match pane {
        // SAFETY: takes no arguments and only reads the Accessibility grant.
        HelperPermissionPane::Accessibility => unsafe { AXIsProcessTrusted() != 0 },
        // SAFETY: takes no arguments and only reads the Screen Recording grant.
        HelperPermissionPane::ScreenRecording => unsafe { CGPreflightScreenCaptureAccess() != 0 },
        HelperPermissionPane::Microphone => false,
    }
}

/// Triggers the native OS consent prompt (where applicable) and opens the matching Settings pane.
///
/// Never prompts Microphone TCC on `Orbyn Computer Use.app` (which never accesses audio).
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
        HelperPermissionPane::Microphone => open_settings_url(pane.settings_url()),
    }
}

/// Pure helper computing whether the Screen Recording relaunch hint should be displayed.
pub const fn screen_recording_requires_relaunch_with(
    granted: bool,
    requested: bool,
) -> Option<bool> {
    Some(!granted && requested)
}

/// Reports whether Screen Recording requires relaunching the helper once granted.
pub fn screen_recording_requires_relaunch(granted: bool) -> Option<bool> {
    screen_recording_requires_relaunch_with(
        granted,
        SCREEN_RECORDING_REQUESTED.load(Ordering::Acquire),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_recording_relaunch_hint_only_shows_after_request_while_ungranted() {
        assert_eq!(
            screen_recording_requires_relaunch_with(false, false),
            Some(false)
        );
        assert_eq!(
            screen_recording_requires_relaunch_with(false, true),
            Some(true)
        );
        assert_eq!(
            screen_recording_requires_relaunch_with(true, false),
            Some(false)
        );
        assert_eq!(
            screen_recording_requires_relaunch_with(true, true),
            Some(false)
        );
        assert_eq!(screen_recording_requires_relaunch(true), Some(false));
    }

    #[test]
    fn helper_never_reports_or_requires_microphone_grant() {
        assert!(!is_granted(HelperPermissionPane::Microphone));
    }
}
