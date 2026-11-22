//! Same-thread main/WRY-container probe; no browser-process or global hooks.
use super::*;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMenu, GetSystemMetrics, PostMessageW, SM_CXDOUBLECLK, SM_CYDOUBLECLK,
    TPM_RETURNCMD, TrackPopupMenu, WM_SYSCOMMAND,
};

pub fn reset_drag(window: &WebviewWindow) {
    let chrome = window.state::<Chrome>();
    if let Ok(mut last) = chrome.last_click.lock() {
        *last = None;
    }
}
pub fn drag(window: &WebviewWindow) -> Result<(), &'static str> {
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: stack-owned POINT is writable; these User32 queries need no handle or retained pointer.
    let (interval, width, height) = unsafe {
        if GetCursorPos(&mut point) == 0 {
            return Err("unavailable");
        }
        (
            std::time::Duration::from_millis(GetDoubleClickTime() as u64),
            GetSystemMetrics(SM_CXDOUBLECLK),
            GetSystemMetrics(SM_CYDOUBLECLK),
        )
    };
    let now = std::time::Instant::now();
    let chrome = window.state::<Chrome>();
    let mut previous = chrome.last_click.lock().map_err(|_| "unavailable")?;
    let double = previous.as_ref().is_some_and(|(at, x, y)| {
        now.duration_since(*at) <= interval
            && (point.x as i64 - *x as i64).abs() <= (width / 2) as i64
            && (point.y as i64 - *y as i64).abs() <= (height / 2) as i64
    });
    *previous = if double {
        None
    } else {
        Some((now, point.x, point.y))
    };
    drop(previous);
    if double {
        super::toggle_maximize(window)
    } else {
        window.start_dragging().map_err(|_| "unavailable")
    }
}
pub fn system_menu(window: &WebviewWindow) -> Result<(), &'static str> {
    reset_drag(window);
    let hwnd = window.hwnd().map_err(|_| "unavailable")?.0;
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: Tauri owns this live HWND; GetSystemMenu returns its borrowed menu. TrackPopupMenu is synchronous
    // on the UI thread and retains neither stack POINT nor HWND beyond the call. Never destroy the borrowed menu.
    unsafe {
        if GetCursorPos(&mut point) == 0 {
            return Err("unavailable");
        }
        let menu = GetSystemMenu(hwnd as _, 0);
        if menu.is_null() {
            return Err("unavailable");
        }
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD,
            point.x,
            point.y,
            0,
            hwnd as _,
            std::ptr::null(),
        );
        if command != 0 && PostMessageW(hwnd as _, WM_SYSCOMMAND, command as usize, 0) == 0 {
            return Err("unavailable");
        }
    }
    Ok(())
}

use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetClientRect, GetWindowThreadProcessId, HTCLIENT,
    HTMAXBUTTON, HTTRANSPARENT, IsChild, WM_NCDESTROY, WM_NCHITTEST, WM_NCMOUSEMOVE,
};

const SUBCLASS_ID: usize = 0x4f524259;
#[derive(Clone, Copy, Debug, PartialEq)]
struct HitRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
impl HitRect {
    fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}
fn maximize_rect(width: i32, height: i32, scale: f64, zoom: f64) -> Option<HitRect> {
    let factor = scale * zoom;
    if !scale.is_finite()
        || !zoom.is_finite()
        || !(0.25..=8.0).contains(&factor)
        || scale <= 0.0
        || zoom <= 0.0
    {
        return None;
    }
    let button = 46.0 * factor;
    let bar = 44.0 * factor;
    if width as f64 <= 3.0 * button || (height as f64) < bar {
        return None;
    }
    Some(HitRect {
        left: (width as f64 - 2.0 * button).ceil() as i32,
        right: (width as f64 - button).floor() as i32,
        top: 0,
        bottom: bar.floor() as i32,
    })
}
fn eligible(
    root: isize,
    candidate: isize,
    child: bool,
    thread: u32,
    process: u32,
    expected_thread: u32,
    expected_process: u32,
) -> bool {
    root != 0
        && candidate != 0
        && (candidate == root || child)
        && thread == expected_thread
        && process == expected_process
}
fn hit(is_main: bool, rect: HitRect, x: i32, y: i32, default: isize) -> Option<isize> {
    if !rect.contains(x, y) || default != HTCLIENT as isize {
        return None;
    }
    Some(if is_main {
        HTMAXBUTTON as isize
    } else {
        HTTRANSPARENT as isize
    })
}
fn owns_callback(root: isize, windows: &[isize], hwnd: isize, data: usize) -> bool {
    root != 0 && root as usize == data && windows.contains(&hwnd)
}

#[derive(Default, Clone, Copy, serde::Serialize)]
struct Counters {
    main_hits: u64,
    container_hits: u64,
    maximize_hits: u64,
    nonclient_maximize_moves: u64,
}
struct Hooks {
    root: isize,
    windows: Vec<isize>,
    scale: f64,
    zoom: f64,
    thread: u32,
    process: u32,
    counters: Counters,
    app: AppHandle,
}
thread_local! { static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) }; }

// The checked identity is supplied only by Tauri's own main HWND, never by a page argument.
unsafe fn owned(root: isize, candidate: isize, thread: u32, process: u32) -> bool {
    let mut actual_process = 0;
    // SAFETY: User32 validates the borrowed HWND; no pointer to its internals is dereferenced here.
    let actual_thread = unsafe { GetWindowThreadProcessId(candidate as HWND, &mut actual_process) };
    let child = unsafe { IsChild(root as HWND, candidate as HWND) } != 0;
    eligible(
        root,
        candidate,
        child,
        actual_thread,
        actual_process,
        thread,
        process,
    )
}
struct Discovery {
    root: isize,
    thread: u32,
    process: u32,
    windows: Vec<isize>,
}
unsafe extern "system" fn discover(hwnd: HWND, data: LPARAM) -> i32 {
    // SAFETY: EnumChildWindows synchronously borrows this stack-owned Discovery for this call only.
    let discovery = unsafe { &mut *(data as *mut Discovery) };
    if !unsafe {
        owned(
            discovery.root,
            hwnd as isize,
            discovery.thread,
            discovery.process,
        )
    } {
        return 1;
    }
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    if length > 0
        && name[..length as usize]
            .iter()
            .copied()
            .eq("WRY_WEBVIEW".encode_utf16())
    {
        discovery.windows.push(hwnd as isize);
    }
    1
}

pub fn prepare(window: &WebviewWindow) -> Result<(), &'static str> {
    uninstall();
    let root = window.hwnd().map_err(|_| "unavailable")?.0 as isize;
    // SAFETY: these identity queries return values, and the caller runs on Tauri's UI thread.
    let (thread, process) = unsafe { (GetCurrentThreadId(), GetCurrentProcessId()) };
    if !unsafe { owned(root, root, thread, process) } {
        return Err("unsupported_hit_test");
    }
    let mut discovery = Discovery {
        root,
        thread,
        process,
        windows: Vec::new(),
    };
    // SAFETY: the enumeration is restricted to this owned parent. Callback state is stack-owned until it returns.
    unsafe {
        EnumChildWindows(
            root as HWND,
            Some(discover),
            &mut discovery as *mut Discovery as LPARAM,
        );
    }
    if discovery.windows.len() != 1 {
        return Err("unsupported_hit_test");
    }
    let windows = vec![root, discovery.windows[0]];
    let mut installed = Vec::new();
    for hwnd in &windows {
        // SAFETY: owned() has proved same process/UI thread and parent ancestry. Callback data is an integer HWND,
        // not an allocation/pointer; the thread-local owner outlives registration and teardown removes every hook.
        if unsafe { SetWindowSubclass(*hwnd as HWND, Some(subclass), SUBCLASS_ID, root as usize) }
            == 0
        {
            for previous in installed {
                unsafe {
                    RemoveWindowSubclass(previous as HWND, Some(subclass), SUBCLASS_ID);
                }
            }
            return Err("unsupported_hit_test");
        }
        installed.push(*hwnd);
    }
    HOOKS.with(|slot| {
        *slot.borrow_mut() = Some(Hooks {
            root,
            windows,
            scale: 1.0,
            zoom: 1.0,
            thread,
            process,
            counters: Counters::default(),
            app: window.app_handle().clone(),
        })
    });
    refresh(window);
    Ok(())
}

pub fn refresh(window: &WebviewWindow) {
    let Ok(scale) = window.scale_factor() else {
        return;
    };
    let zoom = window.state::<crate::menu::Zoom>();
    let Ok(zoom) = zoom.0.lock().map(|value| *value) else {
        return;
    };
    // No native API is called while a thread-local or application mutex is held.
    HOOKS.with(|slot| {
        if let Some(hooks) = slot.borrow_mut().as_mut() {
            hooks.scale = scale;
            hooks.zoom = zoom;
        }
    });
}

pub fn uninstall() {
    let previous = HOOKS.with(|slot| slot.borrow_mut().take());
    if let Some(hooks) = previous {
        for hwnd in hooks.windows {
            // SAFETY: only handles installed by prepare are considered, and current identity/ancestry is checked.
            if unsafe { owned(hooks.root, hwnd, hooks.thread, hooks.process) } {
                unsafe {
                    RemoveWindowSubclass(hwnd as HWND, Some(subclass), SUBCLASS_ID);
                }
            }
        }
    }
}

pub fn probe_state() -> serde_json::Value {
    HOOKS.with(|slot| match slot.borrow().as_ref() {
        Some(hooks) => serde_json::json!({ "installed": true, "owned_windows": hooks.windows.len(), "counters": hooks.counters }),
        None => serde_json::json!({ "installed": false }),
    })
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        let registered = HOOKS.with(|slot| {
            slot.try_borrow().ok().is_some_and(|slot| {
                slot.as_ref()
                    .is_some_and(|h| owns_callback(h.root, &h.windows, hwnd as isize, data))
            })
        });
        if !registered {
            return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
        }
        let app = HOOKS.with(|slot| slot.borrow().as_ref().map(|h| h.app.clone()));
        // SAFETY: this callback is executing on the very window whose registration is removed.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass), SUBCLASS_ID);
        }
        uninstall();
        if hwnd as usize != data {
            if let Some(window) = app.and_then(|app| app.get_webview_window("main")) {
                super::restore(&window);
            }
        }
        return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    }
    // Delegate first, preserving Wry/Tao's resize edges and all non-client behavior outside our maximize target.
    let default = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message != WM_NCHITTEST && message != WM_NCMOUSEMOVE {
        return default;
    }
    let facts = HOOKS.with(|slot| {
        slot.try_borrow().ok().and_then(|slot| {
            slot.as_ref().map(|h| {
                (
                    h.root,
                    h.windows.contains(&(hwnd as isize)),
                    h.scale,
                    h.zoom,
                    h.thread,
                    h.process,
                )
            })
        })
    });
    let Some((root, registered, scale, zoom, thread, process)) = facts else {
        return default;
    };
    if !registered
        || root as usize != data
        || !unsafe { owned(root, hwnd as isize, thread, process) }
    {
        return default;
    }
    if message == WM_NCMOUSEMOVE {
        if hwnd as isize == root && wparam == HTMAXBUTTON as usize {
            HOOKS.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    if let Some(h) = slot.as_mut() {
                        h.counters.nonclient_maximize_moves =
                            h.counters.nonclient_maximize_moves.saturating_add(1);
                    }
                }
            });
        }
        return default;
    }
    let mut bounds = RECT::default();
    // WM_NCHITTEST coordinates are signed screen pixels, including negative monitor origins.
    let mut point = POINT {
        x: lparam as i16 as i32,
        y: (lparam >> 16) as i16 as i32,
    };
    if unsafe { GetClientRect(root as HWND, &mut bounds) } == 0
        || unsafe { ScreenToClient(root as HWND, &mut point) } == 0
    {
        return default;
    }
    let Some(rect) = maximize_rect(
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
        scale,
        zoom,
    ) else {
        return default;
    };
    let result = hit(hwnd as isize == root, rect, point.x, point.y, default);
    HOOKS.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(h) = slot.as_mut() {
                if hwnd as isize == root {
                    h.counters.main_hits = h.counters.main_hits.saturating_add(1);
                } else {
                    h.counters.container_hits = h.counters.container_hits.saturating_add(1);
                }
                if result == Some(HTMAXBUTTON as isize) {
                    h.counters.maximize_hits = h.counters.maximize_hits.saturating_add(1);
                }
            }
        }
    });
    result.unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry_uses_current_monitor_scale_and_webview_zoom_and_excludes_close() {
        let rect = maximize_rect(1920, 1080, 1.5, 1.25).unwrap();
        assert!(rect.contains(1780, 20));
        assert!(!rect.contains(1919, 20));
        assert!(!rect.contains(1780, 90));
        assert!(maximize_rect(100, 20, 1.0, 1.0).is_none());
        assert!(maximize_rect(1920, 1080, f64::NAN, 1.0).is_none());
    }
    #[test]
    fn foreign_threads_processes_and_unrelated_windows_are_rejected() {
        assert!(eligible(1, 2, true, 10, 20, 10, 20));
        assert!(!eligible(1, 2, true, 11, 20, 10, 20));
        assert!(!eligible(1, 2, true, 10, 21, 10, 20));
        assert!(!eligible(1, 2, false, 10, 20, 10, 20));
        assert!(!eligible(1, 0, true, 10, 20, 10, 20));
    }
    #[test]
    fn only_owned_container_yields_to_parent_and_resize_hits_are_never_replaced() {
        let rect = maximize_rect(1000, 700, 1.0, 1.0).unwrap();
        assert_eq!(
            hit(true, rect, 920, 20, HTCLIENT as isize),
            Some(HTMAXBUTTON as isize)
        );
        assert_eq!(
            hit(false, rect, 920, 20, HTCLIENT as isize),
            Some(HTTRANSPARENT as isize)
        );
        assert_eq!(hit(true, rect, 920, 1, 12), None);
        assert_eq!(hit(true, rect, -920, 20, HTCLIENT as isize), None);
    }
    #[test]
    fn destruction_only_retires_the_current_registered_chain() {
        let registered = [100, 200];
        assert!(owns_callback(100, &registered, 200, 100));
        assert!(owns_callback(100, &registered, 100, 100));
        assert!(!owns_callback(100, &registered, 300, 100));
        assert!(!owns_callback(100, &registered, 200, 999));
        assert!(!owns_callback(100, &[], 200, 100));
    }
}
