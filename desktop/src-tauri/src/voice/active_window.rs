//! Opt-in frontmost active-window query for Streaming Voice context.
//!
//! Respects protected-app exclusions (password managers, Keychain Access, Passwords,
//! SecurityAgent, and OS auth dialogs) before reading any window title so sensitive
//! metadata is never captured or leaked.

use orbyn_voice::{ActiveWindowContext, is_protected_active_window};

/// Returns `Some(ctx)` only if `ctx` has a non-empty `active_app_id` and is not a protected app.
pub(super) fn sanitize_window_context(ctx: ActiveWindowContext) -> Option<ActiveWindowContext> {
    if ctx.active_app_id.trim().is_empty() || is_protected_active_window(&ctx) {
        return None;
    }
    Some(ctx)
}

/// Captures the currently frontmost application's safe [`ActiveWindowContext`], returning
/// `None` if unavailable or if the frontmost app is protected.
pub(super) fn capture_frontmost_window() -> Option<ActiveWindowContext> {
    #[cfg(target_os = "macos")]
    {
        macos::capture_frontmost_window()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CStr, c_char, c_void};

    use objc2::msg_send;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::NSWorkspace;
    use orbyn_voice::{ActiveWindowContext, is_protected_voice_app};

    use super::sanitize_window_context;

    type CFArrayRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFNumberRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFIndex = isize;

    const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1 << 0;
    const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT64_TYPE: i32 = 4;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFArrayRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
        fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: CFIndex,
            encoding: u32,
        ) -> u8;
        fn CFNumberGetValue(number: CFNumberRef, the_type: i32, value_ptr: *mut c_void) -> u8;
    }

    struct OwnedCf(CFTypeRef);

    impl Drop for OwnedCf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was created with +1 retain count by a Copy/Create CF function.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn dict_get_i64(dict: CFDictionaryRef, key_cstr: &CStr) -> Option<i64> {
        let key = OwnedCf(unsafe {
            CFStringCreateWithCString(
                std::ptr::null(),
                key_cstr.as_ptr(),
                K_CF_STRING_ENCODING_UTF8,
            )
        });
        if key.0.is_null() {
            return None;
        }
        let val = unsafe { CFDictionaryGetValue(dict, key.0) };
        if val.is_null() {
            return None;
        }
        let mut out: i64 = 0;
        let ok = unsafe {
            CFNumberGetValue(
                val,
                K_CF_NUMBER_SINT64_TYPE,
                (&mut out as *mut i64).cast::<c_void>(),
            )
        };
        if ok != 0 { Some(out) } else { None }
    }

    fn dict_get_string(dict: CFDictionaryRef, key_cstr: &CStr) -> Option<String> {
        let key = OwnedCf(unsafe {
            CFStringCreateWithCString(
                std::ptr::null(),
                key_cstr.as_ptr(),
                K_CF_STRING_ENCODING_UTF8,
            )
        });
        if key.0.is_null() {
            return None;
        }
        let val = unsafe { CFDictionaryGetValue(dict, key.0) };
        if val.is_null() {
            return None;
        }
        let mut buf = [0_i8; 512];
        let ok = unsafe {
            CFStringGetCString(
                val,
                buf.as_mut_ptr().cast::<c_char>(),
                buf.len() as CFIndex,
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        if ok == 0 {
            return None;
        }
        let cstr = unsafe { CStr::from_ptr(buf.as_ptr().cast::<c_char>()) };
        let text = cstr.to_string_lossy().trim().to_owned();
        if text.is_empty() { None } else { Some(text) }
    }

    fn frontmost_window_for_pid(pid: i64) -> (Option<String>, Option<String>) {
        let options =
            K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS;
        let list = OwnedCf(unsafe { CGWindowListCopyWindowInfo(options, 0) });
        if list.0.is_null() {
            return (None, None);
        }
        let count = unsafe { CFArrayGetCount(list.0) };
        for idx in 0..count {
            let dict = unsafe { CFArrayGetValueAtIndex(list.0, idx) };
            if dict.is_null() {
                continue;
            }
            if dict_get_i64(dict, c"kCGWindowOwnerPID") != Some(pid) {
                continue;
            }
            if dict_get_i64(dict, c"kCGWindowLayer") != Some(0) {
                continue;
            }
            let window_id = dict_get_i64(dict, c"kCGWindowNumber").map(|id| id.to_string());
            let title = dict_get_string(dict, c"kCGWindowName");
            return (window_id, title);
        }
        (None, None)
    }

    pub(super) fn capture_frontmost_window() -> Option<ActiveWindowContext> {
        autoreleasepool(|_| {
            let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
            // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t` (`i32`).
            let pid_raw: i32 = unsafe { msg_send![&*app, processIdentifier] };
            let pid = i64::from(pid_raw);
            let bundle_id = app
                .bundleIdentifier()
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty());
            let app_name = app
                .localizedName()
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty());

            // Fail closed: if both bundle_id and app_name are absent, we cannot verify owner
            // against protected-app exclusions, so never read kCGWindowName.
            if bundle_id.is_none() && app_name.is_none() {
                return None;
            }

            // Hard-block protected apps BEFORE querying any CGWindowList title metadata.
            if bundle_id.as_deref().is_some_and(is_protected_voice_app)
                || app_name.as_deref().is_some_and(is_protected_voice_app)
            {
                return None;
            }

            let active_app_id = bundle_id.unwrap_or_else(|| format!("pid:{pid}"));
            let (active_window_id, window_title) = if pid > 0 {
                frontmost_window_for_pid(pid)
            } else {
                (None, None)
            };

            sanitize_window_context(ActiveWindowContext {
                active_app_id,
                active_window_id,
                app_name,
                window_title,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_window_context_blocks_protected_apps_and_keeps_regular_apps() {
        let protected = [
            ("com.agilebits.onepassword7", "1Password", "Bank Password"),
            ("com.apple.keychainaccess", "Keychain Access", "login"),
            ("com.apple.Passwords", "Passwords", "All Passwords"),
            ("com.apple.SecurityAgent", "SecurityAgent", "Touch ID"),
        ];
        for (app_id, name, title) in protected {
            let ctx = ActiveWindowContext {
                active_app_id: app_id.to_owned(),
                active_window_id: Some("10".to_owned()),
                app_name: Some(name.to_owned()),
                window_title: Some(title.to_owned()),
            };
            assert!(
                sanitize_window_context(ctx).is_none(),
                "must block {app_id}"
            );
        }

        let terminal = ActiveWindowContext {
            active_app_id: "com.apple.Terminal".to_owned(),
            active_window_id: Some("42".to_owned()),
            app_name: Some("Terminal".to_owned()),
            window_title: Some("orbyn-engineering".to_owned()),
        };
        assert_eq!(sanitize_window_context(terminal.clone()), Some(terminal));
    }
}
