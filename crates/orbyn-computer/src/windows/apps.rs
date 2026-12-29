#![cfg(windows)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;

use image::ExtendedColorType;
use image::ImageEncoder;
use image::codecs::png::PngEncoder;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW, GetDesktopWindow, GetForegroundWindow,
    GetIconInfo, GetShellWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, HICON, ICON_BIG, ICON_SMALL, ICON_SMALL2, ICONINFO, IsIconic,
    IsWindow, IsWindowVisible, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETICON,
};
use windows_sys::core::BOOL;

use crate::normalize::bound_icon_png;
use crate::types::{ComputerError, NativeApp, NativeWindow, Rect};

const MAX_TITLE_UNITS: usize = 4096;
const ICON_QUERY_TIMEOUT_MS: u32 = 100;
const MAX_ICON_SOURCE_DIM: i32 = 1024;

#[derive(Debug, Clone)]
struct WindowRecord {
    hwnd: HWND,
    pid: u32,
    title: String,
    bounds: Rect,
    is_minimized: bool,
}

pub(crate) fn hwnd_from_u64(window_id: u64) -> Result<HWND, ComputerError> {
    let raw = usize::try_from(window_id)
        .ok()
        .filter(|&v| v != 0)
        .ok_or(ComputerError::WindowNotFound(window_id))?;
    let hwnd = raw as HWND;
    // SAFETY: `IsWindow` safely validates whether `hwnd` refers to a live window handle.
    if unsafe { IsWindow(hwnd) } == 0 {
        return Err(ComputerError::WindowNotFound(window_id));
    }
    Ok(hwnd)
}

pub(crate) fn list_running_apps() -> Result<Vec<NativeApp>, ComputerError> {
    let windows = enumerate_top_level_windows()?;
    let fg_pid = foreground_pid();

    let mut seen: HashMap<u32, (HWND, String)> = HashMap::new();
    let mut ordered_pids: Vec<u32> = Vec::new();

    for win in windows {
        if win.pid == 0 {
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(entry) = seen.entry(win.pid) {
            entry.insert((win.hwnd, win.title));
            ordered_pids.push(win.pid);
        }
    }

    let mut apps = Vec::with_capacity(ordered_pids.len());
    for pid in ordered_pids {
        let Some((hwnd, fallback_title)) = seen.get(&pid) else {
            continue;
        };
        let image_path = process_image_path(pid);
        let exe_name = file_name_of(&image_path);
        let bundle_id = if exe_name.is_empty() {
            None
        } else {
            Some(exe_name.clone())
        };
        let app_id = derive_app_id(pid, &exe_name);
        let display_name = derive_display_name(&image_path, fallback_title, pid);
        let icon_png = extract_window_icon_png(*hwnd);

        apps.push(NativeApp {
            id: app_id,
            name: display_name,
            pid,
            bundle_id,
            icon_png,
            is_active: fg_pid == Some(pid),
        });
    }

    Ok(apps)
}

pub(crate) fn list_app_windows(app_id: &str) -> Result<Vec<NativeWindow>, ComputerError> {
    let target = app_id.trim();
    if target.is_empty() {
        return Err(ComputerError::AppNotFound(app_id.to_string()));
    }

    let windows = enumerate_top_level_windows()?;
    // SAFETY: `GetForegroundWindow` takes no arguments and returns the foreground HWND or null.
    let fg_hwnd = unsafe { GetForegroundWindow() };

    let mut path_cache: HashMap<u32, String> = HashMap::new();
    let mut matched = Vec::new();

    for win in windows {
        let exe_name = path_cache
            .entry(win.pid)
            .or_insert_with(|| file_name_of(&process_image_path(win.pid)));
        let win_app_id = derive_app_id(win.pid, exe_name);
        let pid_id = format!("pid:{}", win.pid);

        if win_app_id.eq_ignore_ascii_case(target)
            || pid_id.eq_ignore_ascii_case(target)
            || (!exe_name.is_empty() && exe_name.eq_ignore_ascii_case(target))
        {
            matched.push(NativeWindow {
                id: win.hwnd as usize as u64,
                app_id: win_app_id,
                pid: win.pid,
                title: win.title,
                bounds: win.bounds,
                is_focused: std::ptr::eq(win.hwnd as *const c_void, fg_hwnd as *const c_void),
                is_minimized: win.is_minimized,
            });
        }
    }

    Ok(matched)
}

pub(crate) fn find_window_by_id(window_id: u64) -> Result<NativeWindow, ComputerError> {
    let hwnd = hwnd_from_u64(window_id)?;
    let pid = window_pid(hwnd);
    let exe_name = if pid != 0 {
        file_name_of(&process_image_path(pid))
    } else {
        String::new()
    };
    let app_id = derive_app_id(pid, &exe_name);
    let title = window_title(hwnd);
    let bounds = window_bounds(hwnd)?;
    // SAFETY: `GetForegroundWindow` takes no arguments and returns the foreground HWND or null.
    let fg_hwnd = unsafe { GetForegroundWindow() };
    // SAFETY: `hwnd` was validated by `IsWindow` above and `IsIconic` only reads minimized state.
    let is_minimized = unsafe { IsIconic(hwnd) } != 0;

    Ok(NativeWindow {
        id: window_id,
        app_id,
        pid,
        title,
        bounds,
        is_focused: std::ptr::eq(hwnd as *const c_void, fg_hwnd as *const c_void),
        is_minimized,
    })
}

fn enumerate_top_level_windows() -> Result<Vec<WindowRecord>, ComputerError> {
    struct EnumState {
        shell: HWND,
        desktop: HWND,
        windows: Vec<WindowRecord>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is a valid pointer to `EnumState` allocated on the caller's stack for
        // the duration of `EnumWindows`.
        let state = unsafe { &mut *(lparam as *mut EnumState) };
        if hwnd.is_null()
            || std::ptr::eq(hwnd as *const c_void, state.shell as *const c_void)
            || std::ptr::eq(hwnd as *const c_void, state.desktop as *const c_void)
        {
            return 1;
        }
        // SAFETY: `hwnd` is a top-level handle supplied by `EnumWindows`.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }

        let pid = window_pid(hwnd);
        if pid == 0 {
            return 1;
        }
        let Ok(bounds) = window_bounds(hwnd) else {
            return 1;
        };
        // SAFETY: `hwnd` is live during enumeration and `IsIconic` only reads minimized state.
        let is_minimized = unsafe { IsIconic(hwnd) } != 0;
        let title = window_title(hwnd);

        state.windows.push(WindowRecord {
            hwnd,
            pid,
            title,
            bounds,
            is_minimized,
        });
        1
    }

    // SAFETY: `GetShellWindow` and `GetDesktopWindow` take no arguments and return system HWNDs.
    let mut state = EnumState {
        shell: unsafe { GetShellWindow() },
        desktop: unsafe { GetDesktopWindow() },
        windows: Vec::new(),
    };

    let lparam = (&mut state as *mut EnumState) as isize;
    // SAFETY: `enum_proc` matches `WNDENUMPROC` and `lparam` points to `state`, which stays alive
    // until `EnumWindows` returns synchronously.
    let ok = unsafe { EnumWindows(Some(enum_proc), lparam) };
    if ok == 0 {
        return Err(ComputerError::PlatformError(
            "EnumWindows failed".to_string(),
        ));
    }

    Ok(state.windows)
}

fn foreground_pid() -> Option<u32> {
    // SAFETY: `GetForegroundWindow` takes no arguments and returns a handle or null.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let pid = window_pid(hwnd);
    if pid == 0 { None } else { Some(pid) }
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0_u32;
    // SAFETY: `hwnd` is a window handle and `pid` is a valid writable out-parameter.
    let _ = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

fn window_bounds(hwnd: HWND) -> Result<Rect, ComputerError> {
    let mut rect = RECT::default();
    // SAFETY: `hwnd` is a window handle and `rect` is a valid writable out-parameter.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(ComputerError::PlatformError(
            "GetWindowRect failed".to_string(),
        ));
    }
    let width = (rect.right - rect.left).max(0) as f64;
    let height = (rect.bottom - rect.top).max(0) as f64;
    Ok(Rect::new(rect.left as f64, rect.top as f64, width, height))
}

fn window_title(hwnd: HWND) -> String {
    // SAFETY: `hwnd` is a live window handle and the call only queries title length.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let capacity = (len as usize + 1).min(MAX_TITLE_UNITS);
    let mut buf = vec![0_u16; capacity];
    // SAFETY: `buf` has `capacity` writable UTF-16 code units.
    let written = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), capacity as i32) };
    if written <= 0 {
        return String::new();
    }
    let written = (written as usize).min(capacity);
    String::from_utf16_lossy(&buf[..written])
}

fn process_image_path(pid: u32) -> String {
    // SAFETY: `PROCESS_QUERY_LIMITED_INFORMATION` only requests read access to image metadata.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return String::new();
    }
    let _guard = ProcessHandle(handle);

    let mut buf = [0_u16; 1024];
    let mut size = buf.len() as u32;
    // SAFETY: `handle` is live, `buf` is writable for `size` UTF-16 units, and `size` receives
    // the actual written count.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
    if ok == 0 {
        return String::new();
    }
    let len = (size as usize).min(buf.len());
    String::from_utf16_lossy(&buf[..len])
        .trim_end_matches('\0')
        .to_owned()
}

fn derive_app_id(pid: u32, exe_name: &str) -> String {
    if !exe_name.is_empty() {
        exe_name.to_owned()
    } else {
        format!("pid:{pid}")
    }
}

fn derive_display_name(image_path: &str, fallback_title: &str, pid: u32) -> String {
    let from_path = app_name_from_path(image_path);
    if !from_path.is_empty() {
        from_path
    } else if !fallback_title.is_empty() {
        fallback_title.to_owned()
    } else {
        format!("pid:{pid}")
    }
}

fn file_name_of(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn app_name_from_path(path: &str) -> String {
    let name = file_name_of(path);
    let stem_len = name.len().saturating_sub(4);
    let is_exe = name
        .get(stem_len..)
        .is_some_and(|ext| ext.eq_ignore_ascii_case(".exe"));
    if is_exe {
        name[..stem_len].to_owned()
    } else {
        name
    }
}

fn query_window_hicon(hwnd: HWND) -> HICON {
    for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
        let mut result = 0_usize;
        // SAFETY: `SendMessageTimeoutW` safely queries `WM_GETICON` with `SMTO_ABORTIFHUNG` so a
        // hung window never blocks discovery.
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                kind as usize,
                0,
                SMTO_ABORTIFHUNG,
                ICON_QUERY_TIMEOUT_MS,
                &mut result,
            )
        };
        if ok != 0 && result != 0 {
            return result as HICON;
        }
    }

    for index in [GCLP_HICON, GCLP_HICONSM] {
        // SAFETY: `hwnd` is a live window handle and `GetClassLongPtrW` reads class icon metadata.
        let raw = unsafe { GetClassLongPtrW(hwnd, index) };
        if raw != 0 {
            return raw as HICON;
        }
    }

    std::ptr::null_mut()
}

fn extract_window_icon_png(hwnd: HWND) -> Option<Vec<u8>> {
    let hicon = query_window_hicon(hwnd);
    if hicon.is_null() {
        return None;
    }

    let mut info = ICONINFO::default();
    // SAFETY: `hicon` is a non-null icon handle and `info` is a valid out-parameter.
    if unsafe { GetIconInfo(hicon, &mut info) } == 0 {
        return None;
    }
    let _mask_guard = BitmapGuard(info.hbmMask);
    let _color_guard = BitmapGuard(info.hbmColor);

    if info.hbmColor.is_null() {
        return None;
    }

    let mut bmp = BITMAP::default();
    // SAFETY: `info.hbmColor` is a live HBITMAP and `bmp` has the exact `BITMAP` size.
    let copied = unsafe {
        GetObjectW(
            info.hbmColor as HGDIOBJ,
            size_of::<BITMAP>() as i32,
            (&mut bmp as *mut BITMAP).cast::<c_void>(),
        )
    };
    if copied == 0
        || bmp.bmWidth <= 0
        || bmp.bmHeight <= 0
        || bmp.bmWidth > MAX_ICON_SOURCE_DIM
        || bmp.bmHeight > MAX_ICON_SOURCE_DIM
    {
        return None;
    }

    let width = bmp.bmWidth as u32;
    let height = bmp.bmHeight as u32;
    let byte_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;

    // SAFETY: `GetDC(null)` acquires the screen DC; `ScreenDc` releases it on drop.
    let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
    if screen_dc.is_null() {
        return None;
    }
    let _dc_guard = ScreenDc(screen_dc);

    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = width as i32;
    bmi.bmiHeader.biHeight = -(height as i32);
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut pixels = vec![0_u8; byte_len];
    // SAFETY: `screen_dc` and `info.hbmColor` are live, and `pixels` has `width * height * 4`
    // writable bytes matching the 32-bpp top-down `bmi` header.
    let scanlines = unsafe {
        GetDIBits(
            screen_dc,
            info.hbmColor,
            0,
            height,
            pixels.as_mut_ptr().cast::<c_void>(),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if scanlines == 0 {
        return None;
    }

    let has_alpha = pixels.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        if !has_alpha {
            px[3] = 255;
        }
    }

    let mut raw_png = Vec::new();
    PngEncoder::new(&mut raw_png)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .ok()?;
    bound_icon_png(&raw_png).ok()
}

struct ProcessHandle(HANDLE);

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` was returned by `OpenProcess` and is closed once on drop.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub(super) struct ScreenDc(pub(super) HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: `self.0` was acquired from `GetDC(null)` and is released once on drop.
        unsafe {
            ReleaseDC(std::ptr::null_mut(), self.0);
        }
    }
}

pub(super) struct BitmapGuard(pub(super) HBITMAP);

impl Drop for BitmapGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an owned bitmap from `GetIconInfo` and is deleted once on drop.
            unsafe {
                DeleteObject(self.0 as HGDIOBJ);
            }
        }
    }
}
