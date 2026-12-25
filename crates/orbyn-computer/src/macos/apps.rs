//! Running application discovery, explicit app launch, and window enumeration on macOS.

use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2::{ClassType, msg_send};
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication,
    NSWorkspace,
};

use super::app_icons::{cached_app_icon_png, icon_cache_key};
use super::cf::{
    CFArrayRef, Cf, cf_array_at, cf_array_len, cf_dict_get, cf_dict_to_rect, cf_to_bool, cf_to_i64,
    cf_to_string,
};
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
    list_running_apps_with_icons(true)
}

fn list_running_apps_with_icons(include_icons: bool) -> Result<Vec<NativeApp>, ComputerError> {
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
            let icon_png = if include_icons {
                let cache_key = icon_cache_key(bundle_id.as_deref(), pid, &name);
                cached_app_icon_png(&cache_key, &app)
            } else {
                None
            };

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

fn find_matching_app(apps: &[NativeApp], app_ref: &str) -> Option<NativeApp> {
    apps.iter()
        .find(|app| {
            app.id.eq_ignore_ascii_case(app_ref)
                || app
                    .bundle_id
                    .as_deref()
                    .is_some_and(|b| b.eq_ignore_ascii_case(app_ref))
                || app.name.eq_ignore_ascii_case(app_ref)
        })
        .cloned()
}

fn activate_pid(pid: u32) {
    let Ok(pid_i32) = i32::try_from(pid) else {
        return;
    };
    autoreleasepool(|_| {
        // SAFETY: `NSRunningApplication` responds to `+runningApplicationWithProcessIdentifier:`.
        let app: Option<Retained<NSRunningApplication>> = unsafe {
            msg_send![NSRunningApplication::class(), runningApplicationWithProcessIdentifier: pid_i32]
        };
        if let Some(app) = app {
            #[allow(deprecated)]
            let _ = app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
        }
    });
}

fn validate_launch_app_ref(raw: &str) -> Result<&str, ComputerError> {
    if raw.chars().any(char::is_control) {
        return Err(ComputerError::InvalidInput(
            "app_ref must not contain control characters".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ComputerError::InvalidInput(
            "app_ref must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-')
        || trimmed.chars().any(|c| c == '/' || c == '\\')
        || trimmed.contains("..")
    {
        return Err(ComputerError::InvalidInput(format!(
            "invalid app_ref: {trimmed}"
        )));
    }
    Ok(trimmed)
}

fn run_open(flag: &str, app_ref: &str) -> Result<bool, ComputerError> {
    let mut cmd = Command::new("/usr/bin/open");
    // Clear inherited environment so Orbyn tokens / ORBYN_* secrets never reach launched GUI apps.
    cmd.env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for key in ["HOME", "USER", "LOGNAME", "PATH", "LANG", "TMPDIR"] {
        if let Ok(val) = std::env::var(key) {
            cmd.env(key, val);
        }
    }
    let status = cmd.arg(flag).arg(app_ref).status().map_err(|err| {
        ComputerError::PlatformError(format!("failed to invoke open {flag}: {err}"))
    })?;
    Ok(status.success())
}

/// Activates an already-running application matching `app_ref` (by `id`, `bundle_id`, or `name`),
/// or launches it via `/usr/bin/open -b` (falling back to `/usr/bin/open -a`) and waits up to 5s
/// for it to appear in `list_running_apps()`.
pub fn launch_app(app_ref: &str) -> Result<NativeApp, ComputerError> {
    let trimmed = validate_launch_app_ref(app_ref)?;

    if let Some(mut running) = find_matching_app(&list_running_apps_with_icons(false)?, trimmed) {
        activate_pid(running.pid);
        running.is_active = true;
        return Ok(running);
    }

    if !run_open("-b", trimmed)? && !run_open("-a", trimmed)? {
        return Err(ComputerError::AppNotFound(trimmed.to_string()));
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(mut app) = find_matching_app(&list_running_apps_with_icons(false)?, trimmed) {
            activate_pid(app.pid);
            app.is_active = true;
            return Ok(app);
        }
        if Instant::now() >= deadline {
            return Err(ComputerError::AppNotFound(format!(
                "{trimmed} did not appear within 5s after launch"
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Requests graceful termination of a running macOS application matching `app_id`.
///
/// Refuses to terminate the current process, background/prohibited apps, or excluded Orbyn /
/// protected credential applications.
pub fn close_app(app_id: &str) -> Result<(), ComputerError> {
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return Err(ComputerError::InvalidInput(
            "app_id must not be empty".to_string(),
        ));
    }
    let self_pid = std::process::id();
    autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let running = workspace.runningApplications();
        let mut matched = false;
        for idx in 0..running.len() {
            let app = running.objectAtIndex(idx);
            // SAFETY: `NSRunningApplication` responds to `-processIdentifier` returning `pid_t`.
            let pid_raw: i32 = unsafe { msg_send![&*app, processIdentifier] };
            let pid = u32::try_from(pid_raw).ok();
            let pid_match = pid.is_some_and(|p| format!("pid:{p}") == trimmed);
            let bundle_id = app.bundleIdentifier().map(|s| s.to_string());
            let bundle_match = bundle_id.as_deref() == Some(trimmed);
            if !pid_match && !bundle_match {
                continue;
            }
            if pid == Some(self_pid) {
                return Err(ComputerError::PermissionDenied {
                    permission: "close_app".to_string(),
                    detail: "refusing to terminate the helper process itself".to_string(),
                });
            }
            if app.activationPolicy() == NSApplicationActivationPolicy::Prohibited {
                return Err(ComputerError::PermissionDenied {
                    permission: "close_app".to_string(),
                    detail: format!("refusing to terminate prohibited/background app {trimmed}"),
                });
            }
            let name = app.localizedName().map(|s| s.to_string());
            if crate::stream::is_excluded_stream_app(bundle_id.as_deref(), name.as_deref()) {
                return Err(ComputerError::PermissionDenied {
                    permission: "close_app".to_string(),
                    detail: format!("refusing to terminate protected or Orbyn app {trimmed}"),
                });
            }
            matched = true;
            if !app.terminate() {
                return Err(ComputerError::PermissionDenied {
                    permission: "close_app".to_string(),
                    detail: format!("macOS refused to terminate application {trimmed}"),
                });
            }
        }
        if !matched {
            return Err(ComputerError::AppNotFound(trimmed.to_string()));
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_launch_app_ref_rejects_flags_paths_and_control_chars() {
        assert_eq!(
            validate_launch_app_ref("com.apple.Safari").ok(),
            Some("com.apple.Safari")
        );
        assert_eq!(validate_launch_app_ref("TextEdit").ok(), Some("TextEdit"));
        for bad in [
            "",
            "   ",
            "-a",
            "--args",
            "/Applications/1Password.app",
            "..\\Secret.app",
            "foo/../bar",
            "Safari\0evil",
            "Safari\n",
        ] {
            assert!(
                matches!(
                    validate_launch_app_ref(bad),
                    Err(ComputerError::InvalidInput(_))
                ),
                "expected InvalidInput for {bad:?}"
            );
        }
    }

    #[test]
    fn list_running_apps_omits_icons_when_disabled_and_caches_bounded_icons_off_main_thread() {
        let without_icons = list_running_apps_with_icons(false).expect("list apps without icons");
        assert!(without_icons.iter().all(|app| app.icon_png.is_none()));

        let (cold, warm, apps) = std::thread::spawn(|| {
            let t0 = Instant::now();
            let first = list_running_apps().expect("cold list_running_apps");
            let cold = t0.elapsed();
            let t1 = Instant::now();
            let second = list_running_apps().expect("warm list_running_apps");
            assert!(!first.is_empty());
            (cold, t1.elapsed(), second)
        })
        .join()
        .expect("background thread must not panic");

        let mut icon_count = 0usize;
        for bytes in apps.iter().filter_map(|app| app.icon_png.as_deref()) {
            let decoded = image::load_from_memory(bytes).expect("valid PNG icon");
            assert!(
                decoded.width() <= crate::normalize::MAX_ICON_DIMENSION
                    && decoded.height() <= crate::normalize::MAX_ICON_DIMENSION
            );
            icon_count += 1;
        }
        assert!(
            icon_count > 0,
            "expected >=1 icon among {} apps",
            apps.len()
        );
        println!(
            "list_running_apps benchmark: {} apps ({icon_count} icons), cold={cold:?}, warm={warm:?}",
            apps.len()
        );
        assert!(warm < Duration::from_secs(2), "warm={warm:?} cold={cold:?}");
    }
}
