//! Windows non-activating topmost tool-window styling for `live-pill`.
//!
//! Pure extended-style bit helpers are compiled on all targets so unit tests verify the
//! `WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW` bit layout on macOS and Linux CI too.

/// `WS_EX_TOPMOST` (0x0000_0008): keeps the pill above non-topmost windows.
pub const EX_STYLE_TOPMOST: u32 = 0x0000_0008;

/// `WS_EX_TOOLWINDOW` (0x0000_0080): hides the pill from Alt-Tab and the taskbar.
pub const EX_STYLE_TOOLWINDOW: u32 = 0x0000_0080;

/// `WS_EX_APPWINDOW` (0x0004_0000): cleared so the taskbar never creates a pill entry.
pub const EX_STYLE_APPWINDOW: u32 = 0x0004_0000;

/// `WS_EX_NOACTIVATE` (0x0800_0000): prevents clicking the pill from stealing foreground focus.
pub const EX_STYLE_NOACTIVATE: u32 = 0x0800_0000;

/// Adds `WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW` and strips `WS_EX_APPWINDOW`.
pub fn apply_live_pill_ex_style(current: isize) -> isize {
    let required = (EX_STYLE_NOACTIVATE | EX_STYLE_TOPMOST | EX_STYLE_TOOLWINDOW) as isize;
    let cleared = !(EX_STYLE_APPWINDOW as isize);
    (current & cleared) | required
}

/// Checks whether a Win32 extended-style bitmask has all required non-activating pill flags set.
pub fn has_live_pill_ex_style(style: isize) -> bool {
    let required = (EX_STYLE_NOACTIVATE | EX_STYLE_TOPMOST | EX_STYLE_TOOLWINDOW) as isize;
    (style & required) == required && (style & (EX_STYLE_APPWINDOW as isize)) == 0
}

#[cfg(windows)]
pub mod native {
    use tauri::WebviewWindow;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, WDA_EXCLUDEFROMCAPTURE,
    };

    use super::apply_live_pill_ex_style;

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct WinPanelStatus {
        pub non_activating: bool,
        pub screen_capture_excluded: bool,
    }

    pub fn configure_window(window: &WebviewWindow) -> Result<WinPanelStatus, &'static str> {
        let hwnd = window.hwnd().map_err(|_| "unavailable")?.0 as HWND;
        // SAFETY: `hwnd` is a valid top-level window handle owned by Tauri on the main thread.
        unsafe {
            let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next = apply_live_pill_ex_style(current);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            let excluded = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
            Ok(WinPanelStatus {
                non_activating: true,
                screen_capture_excluded: excluded,
            })
        }
    }

    pub fn show_no_activate(window: &WebviewWindow) {
        if let Ok(hwnd) = window.hwnd() {
            let hwnd = hwnd.0 as HWND;
            // SAFETY: `hwnd` is a valid top-level window handle owned by Tauri on the main thread.
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            return;
        }
        let _ = window.show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_noactivate_topmost_toolwindow_and_clears_appwindow() {
        let initial = (EX_STYLE_APPWINDOW | 0x0008_0000) as isize; // APPWINDOW + LAYERED
        let updated = apply_live_pill_ex_style(initial);
        assert!(has_live_pill_ex_style(updated));
        // Preserves unrelated bits such as WS_EX_LAYERED.
        assert_ne!(updated & 0x0008_0000, 0);
        assert_eq!(updated & (EX_STYLE_APPWINDOW as isize), 0);
    }

    #[test]
    fn detects_missing_nonactivating_flags() {
        assert!(!has_live_pill_ex_style(0));
        assert!(!has_live_pill_ex_style(
            (EX_STYLE_TOPMOST | EX_STYLE_TOOLWINDOW) as isize
        ));
        assert!(!has_live_pill_ex_style(
            (EX_STYLE_NOACTIVATE | EX_STYLE_TOPMOST | EX_STYLE_TOOLWINDOW | EX_STYLE_APPWINDOW)
                as isize
        ));
    }
}
