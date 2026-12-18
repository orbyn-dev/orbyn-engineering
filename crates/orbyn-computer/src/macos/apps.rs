//! Running application discovery and window enumeration on macOS.
//! Strictly read-only: never launches apps.

use std::collections::HashSet;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{ClassType, msg_send};
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSBitmapImageFileType, NSBitmapImageRep,
    NSBitmapImageRepPropertyKey, NSRunningApplication, NSWorkspace,
};
use objc2_foundation::NSDictionary;

use super::cf::{
    CFArrayRef, Cf, cf_array_at, cf_array_len, cf_dict_get, cf_dict_to_rect, cf_to_bool, cf_to_i64,
    cf_to_string,
};
use crate::normalize::bound_icon_png;
use crate::types::{ComputerError, NativeApp, NativeWindow};

const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1 << 0;
const K_CG_WINDOW_LIST_OPTION_INCLUDING_WINDOW: u32 = 1 << 3;
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
const K_CG_NULL_WINDOW_ID: u32 = 0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFArrayRef;
}

/// Lists currently running macOS GUI applications without launching any app.
pub fn list_running_apps() -> Result<Vec<NativeApp>, ComputerError> {
    autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let running = workspace.runningApplications();
        let mut apps = Vec::new();

        let count = running.len();
        for idx in 0..count {
            let app = running.objectAtIndex(idx);
            if app.activationPolicy() == NSApplicationActivationPolicy::Prohibited {
                continue;
            }
            // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t` (`i32`).
            let pid_raw: i32 = unsafe { msg_send![&*app, processIdentifier] };
            let Ok(pid) = u32::try_from(pid_raw) else {
                continue;
            };
            if pid == 0 {
                continue;
            }

            let bundle_id = app.bundleIdentifier().map(|s| s.to_string());
            let id = bundle_id.clone().unwrap_or_else(|| format!("pid:{pid}"));
            let name = app
                .localizedName()
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            let is_active = app.isActive();
            let icon_png = extract_app_icon_png(&app);

            apps.push(NativeApp {
                id,
                name,
                pid,
                bundle_id,
                icon_png,
                is_active,
            });
        }

        Ok(apps)
    })
}

/// Best-effort bounded 64x64 PNG icon extraction for an `NSRunningApplication`.
fn extract_app_icon_png(app: &NSRunningApplication) -> Option<Vec<u8>> {
    let icon = app.icon()?;
    let tiff = icon.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let properties = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::new();
    // SAFETY: an empty properties dictionary is valid for PNG encoding on `NSBitmapImageRep`.
    let png_data = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }?;
    bound_icon_png(&png_data.to_vec()).ok()
}

/// Resolves the stable `app_id` (bundle identifier or `pid:<n>`) for a running PID.
fn app_id_for_pid(pid: u32) -> String {
    let Ok(pid_i32) = i32::try_from(pid) else {
        return format!("pid:{pid}");
    };
    // SAFETY: `NSRunningApplication` responds to `+runningApplicationWithProcessIdentifier:`.
    let app: Option<Retained<NSRunningApplication>> = unsafe {
        msg_send![NSRunningApplication::class(), runningApplicationWithProcessIdentifier: pid_i32]
    };
    app.and_then(|app| app.bundleIdentifier())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("pid:{pid}"))
}

/// Returns the PID of the currently frontmost macOS application, if any.
fn frontmost_pid() -> Option<u32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|app| {
            // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t` (`i32`).
            let pid: i32 = unsafe { msg_send![&*app, processIdentifier] };
            u32::try_from(pid).ok()
        })
}

/// Lists on-screen windows belonging to the running application identified by `app_id`.
pub fn list_app_windows(app_id: &str) -> Result<Vec<NativeWindow>, ComputerError> {
    autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let running = workspace.runningApplications();
        let mut matching_pids = HashSet::new();

        for idx in 0..running.len() {
            let app = running.objectAtIndex(idx);
            // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t` (`i32`).
            let pid_raw: i32 = unsafe { msg_send![&*app, processIdentifier] };
            let Ok(pid) = u32::try_from(pid_raw) else {
                continue;
            };
            let bundle_match = app
                .bundleIdentifier()
                .is_some_and(|b| b.to_string() == app_id);
            let pid_match = format!("pid:{pid}") == app_id;
            if bundle_match || pid_match {
                matching_pids.insert(pid);
            }
        }

        if matching_pids.is_empty() {
            return Err(ComputerError::AppNotFound(app_id.to_string()));
        }

        let front_pid = frontmost_pid();
        let options =
            K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS;
        // SAFETY: `CGWindowListCopyWindowInfo` returns a newly created +1 `CFArray` or null.
        let Some(array) =
            Cf::owned(unsafe { CGWindowListCopyWindowInfo(options, K_CG_NULL_WINDOW_ID) })
        else {
            return Ok(Vec::new());
        };

        let mut windows = Vec::new();
        let mut assigned_focus = false;
        let len = cf_array_len(&array);

        for idx in 0..len {
            let Some(dict) = cf_array_at(&array, idx) else {
                continue;
            };
            let Some(pid) = cf_dict_get(&dict, "kCGWindowOwnerPID")
                .and_then(|v| cf_to_i64(&v))
                .and_then(|n| u32::try_from(n).ok())
            else {
                continue;
            };
            if !matching_pids.contains(&pid) {
                continue;
            }
            let layer = cf_dict_get(&dict, "kCGWindowLayer")
                .and_then(|v| cf_to_i64(&v))
                .unwrap_or(-1);
            if layer != 0 {
                continue;
            }
            let Some(window_id) = cf_dict_get(&dict, "kCGWindowNumber")
                .and_then(|v| cf_to_i64(&v))
                .and_then(|n| u64::try_from(n).ok())
            else {
                continue;
            };
            let Some(bounds) =
                cf_dict_get(&dict, "kCGWindowBounds").and_then(|v| cf_dict_to_rect(&v))
            else {
                continue;
            };
            if bounds.width < 1.0 || bounds.height < 1.0 {
                continue;
            }
            let title = cf_dict_get(&dict, "kCGWindowName")
                .and_then(|v| cf_to_string(&v))
                .unwrap_or_default();
            let is_onscreen = cf_dict_get(&dict, "kCGWindowIsOnscreen")
                .and_then(|v| cf_to_bool(&v))
                .unwrap_or(true);
            let is_focused = if !assigned_focus && front_pid == Some(pid) && is_onscreen {
                assigned_focus = true;
                true
            } else {
                false
            };

            windows.push(NativeWindow {
                id: window_id,
                app_id: app_id.to_string(),
                pid,
                title,
                bounds,
                is_focused,
                is_minimized: !is_onscreen,
            });
        }

        Ok(windows)
    })
}

/// Resolves a single window by its WindowServer ID.
pub fn find_window_by_id(window_id: u64) -> Result<NativeWindow, ComputerError> {
    let cg_id = u32::try_from(window_id).map_err(|_| ComputerError::WindowNotFound(window_id))?;
    autoreleasepool(|_| {
        // SAFETY: `CGWindowListCopyWindowInfo` returns a newly created +1 `CFArray` or null.
        let array = Cf::owned(unsafe {
            CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_OPTION_INCLUDING_WINDOW, cg_id)
        })
        .ok_or(ComputerError::WindowNotFound(window_id))?;

        let front_pid = frontmost_pid();
        let len = cf_array_len(&array);
        for idx in 0..len {
            let Some(dict) = cf_array_at(&array, idx) else {
                continue;
            };
            let Some(id) = cf_dict_get(&dict, "kCGWindowNumber")
                .and_then(|v| cf_to_i64(&v))
                .and_then(|n| u64::try_from(n).ok())
            else {
                continue;
            };
            if id != window_id {
                continue;
            }
            let Some(pid) = cf_dict_get(&dict, "kCGWindowOwnerPID")
                .and_then(|v| cf_to_i64(&v))
                .and_then(|n| u32::try_from(n).ok())
            else {
                continue;
            };
            let Some(bounds) =
                cf_dict_get(&dict, "kCGWindowBounds").and_then(|v| cf_dict_to_rect(&v))
            else {
                continue;
            };
            let title = cf_dict_get(&dict, "kCGWindowName")
                .and_then(|v| cf_to_string(&v))
                .unwrap_or_default();
            let is_onscreen = cf_dict_get(&dict, "kCGWindowIsOnscreen")
                .and_then(|v| cf_to_bool(&v))
                .unwrap_or(true);
            let app_id = app_id_for_pid(pid);

            return Ok(NativeWindow {
                id: window_id,
                app_id,
                pid,
                title,
                bounds,
                is_focused: front_pid == Some(pid) && is_onscreen,
                is_minimized: !is_onscreen,
            });
        }

        Err(ComputerError::WindowNotFound(window_id))
    })
}
