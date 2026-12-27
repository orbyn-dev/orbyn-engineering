//! Windows non-activating topmost tool-window styling and `WH_MOUSE_LL` (`LLMHF_INJECTED`)
//! anti-self-click guard for `live-pill`.
//!
//! Pure extended-style bit helpers and injected-click filtering predicates are compiled and
//! tested on all targets so macOS and Linux CI verify the Win32 rules too.

/// `WS_EX_TOPMOST` (0x0000_0008): keeps the pill above non-topmost windows.
pub const EX_STYLE_TOPMOST: u32 = 0x0000_0008;

/// `WS_EX_TOOLWINDOW` (0x0000_0080): hides the pill from Alt-Tab and the taskbar.
pub const EX_STYLE_TOOLWINDOW: u32 = 0x0000_0080;

/// `WS_EX_APPWINDOW` (0x0004_0000): cleared so the taskbar never creates a pill entry.
pub const EX_STYLE_APPWINDOW: u32 = 0x0004_0000;

/// `WS_EX_NOACTIVATE` (0x0800_0000): prevents clicking the pill from stealing foreground focus.
pub const EX_STYLE_NOACTIVATE: u32 = 0x0800_0000;

/// `LLMHF_INJECTED` (0x0000_0001): marks mouse events injected via `SendInput` / `mouse_event`.
pub const LLMHF_INJECTED_FLAG: u32 = 0x0000_0001;

/// `LLMHF_LOWER_IL_INJECTED` (0x0000_0002): marks mouse events injected from a lower integrity level.
pub const LLMHF_LOWER_IL_INJECTED_FLAG: u32 = 0x0000_0002;

/// Win32 mouse message identifiers used by the `WH_MOUSE_LL` anti-self-click filter.
pub const WM_MOUSEMOVE_MSG: u32 = 0x0200;
pub const WM_LBUTTONDOWN_MSG: u32 = 0x0201;
pub const WM_LBUTTONUP_MSG: u32 = 0x0202;
pub const WM_RBUTTONDOWN_MSG: u32 = 0x0204;
pub const WM_RBUTTONUP_MSG: u32 = 0x0205;
pub const WM_MBUTTONDOWN_MSG: u32 = 0x0207;
pub const WM_MBUTTONUP_MSG: u32 = 0x0208;
pub const WM_MOUSEWHEEL_MSG: u32 = 0x020A;
pub const WM_XBUTTONDOWN_MSG: u32 = 0x020B;
pub const WM_XBUTTONUP_MSG: u32 = 0x020C;
pub const WM_MOUSEHWHEEL_MSG: u32 = 0x020E;

const BTN_LEFT: u8 = 1 << 0;
const BTN_RIGHT: u8 = 1 << 1;
const BTN_MIDDLE: u8 = 1 << 2;
const BTN_X: u8 = 1 << 3;

/// Tag placed in `MOUSEINPUT.dwExtraInfo` by Orbyn Computer Use synthetic input.
pub const SYNTHETIC_EVENT_EXTRA_INFO: usize = orbyn_contracts::ORBYN_SYNTHETIC_EVENT_TAG as usize;

/// Screen-space rectangle matching Win32 `RECT` (`[left, right) x [top, bottom)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Adds `WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW` and strips `WS_EX_APPWINDOW`.
pub fn apply_live_pill_ex_style(current: isize) -> isize {
    let required = (EX_STYLE_NOACTIVATE | EX_STYLE_TOPMOST | EX_STYLE_TOOLWINDOW) as isize;
    let cleared = !(EX_STYLE_APPWINDOW as isize);
    (current & cleared) | required
}

/// Keeps `WS_EX_TOPMOST | WS_EX_TOOLWINDOW` while clearing `WS_EX_NOACTIVATE` and
/// `WS_EX_APPWINDOW` so keyboard-only users can explicitly focus and operate pill controls.
pub fn apply_live_pill_focusable_ex_style(current: isize) -> isize {
    apply_live_pill_ex_style(current) & !(EX_STYLE_NOACTIVATE as isize)
}

/// Checks whether a Win32 extended-style bitmask has all required non-activating pill flags set.
#[cfg(test)]
pub fn has_live_pill_ex_style(style: isize) -> bool {
    let required = (EX_STYLE_NOACTIVATE | EX_STYLE_TOPMOST | EX_STYLE_TOOLWINDOW) as isize;
    (style & required) == required && (style & (EX_STYLE_APPWINDOW as isize)) == 0
}

/// Returns `true` for mouse button and wheel messages inspected by the anti-self-click filter.
/// `WM_MOUSEMOVE` is intentionally allowed through so pointer tracking is never frozen.
pub fn is_mouse_action_message(msg: u32) -> bool {
    matches!(
        msg,
        WM_LBUTTONDOWN_MSG
            | WM_LBUTTONUP_MSG
            | WM_RBUTTONDOWN_MSG
            | WM_RBUTTONUP_MSG
            | WM_MBUTTONDOWN_MSG
            | WM_MBUTTONUP_MSG
            | WM_MOUSEWHEEL_MSG
            | WM_XBUTTONDOWN_MSG
            | WM_XBUTTONUP_MSG
            | WM_MOUSEHWHEEL_MSG
    )
}

fn button_down_bit(msg: u32) -> Option<u8> {
    match msg {
        WM_LBUTTONDOWN_MSG => Some(BTN_LEFT),
        WM_RBUTTONDOWN_MSG => Some(BTN_RIGHT),
        WM_MBUTTONDOWN_MSG => Some(BTN_MIDDLE),
        WM_XBUTTONDOWN_MSG => Some(BTN_X),
        _ => None,
    }
}

fn button_up_bit(msg: u32) -> Option<u8> {
    match msg {
        WM_LBUTTONUP_MSG => Some(BTN_LEFT),
        WM_RBUTTONUP_MSG => Some(BTN_RIGHT),
        WM_MBUTTONUP_MSG => Some(BTN_MIDDLE),
        WM_XBUTTONUP_MSG => Some(BTN_X),
        _ => None,
    }
}

/// Pure predicate for the Windows `WH_MOUSE_LL` anti-self-click guard:
/// - Drops Orbyn-injected (`LLMHF_INJECTED` + `ORBYN_SYNTHETIC_EVENT_TAG`) button-down and wheel
///   events targeting the visible `live-pill` screen rectangle.
/// - Drops a button-up event only when its matching button-down was suppressed (so an injected drag
///   started outside the pill and released over it completes cleanly instead of sticking down).
/// - Always allows physical human clicks and foreign/RDP/accessibility injected input.
pub fn decide_injected_mouse_event(
    suppressed_buttons: &mut u8,
    pill_rect: Option<ScreenRect>,
    visible: bool,
    msg: u32,
    pt_x: i32,
    pt_y: i32,
    flags: u32,
    extra_info: usize,
) -> bool {
    let injected = (flags & (LLMHF_INJECTED_FLAG | LLMHF_LOWER_IL_INJECTED_FLAG)) != 0;
    if !injected || extra_info != SYNTHETIC_EVENT_EXTRA_INFO || !is_mouse_action_message(msg) {
        return false;
    }
    if let Some(bit) = button_up_bit(msg) {
        if (*suppressed_buttons & bit) != 0 {
            *suppressed_buttons &= !bit;
            return true;
        }
        return false;
    }
    let hits_pill = visible && pill_rect.is_some_and(|rect| rect.contains(pt_x, pt_y));
    if !hits_pill {
        return false;
    }
    if let Some(bit) = button_down_bit(msg) {
        *suppressed_buttons |= bit;
    }
    true
}

#[cfg(windows)]
pub mod native {
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;

    use tauri::WebviewWindow;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GWL_EXSTYLE, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
        GetWindowRect, HHOOK, HWND_TOPMOST, IsWindow, IsWindowVisible, LLMHF_INJECTED,
        LLMHF_LOWER_IL_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
        PostThreadMessageW, SW_SHOW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowDisplayAffinity,
        SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx,
        WDA_EXCLUDEFROMCAPTURE, WH_MOUSE_LL, WM_QUIT,
    };

    use super::{
        SYNTHETIC_EVENT_EXTRA_INFO, ScreenRect, apply_live_pill_ex_style,
        apply_live_pill_focusable_ex_style, decide_injected_mouse_event, is_mouse_action_message,
    };

    /// Lock-free target `HWND` and suppressed-button bitmask read by `WH_MOUSE_LL`.
    static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
    static SUPPRESSED_BUTTONS: AtomicU8 = AtomicU8::new(0);

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct WinPanelStatus {
        pub non_activating: bool,
        pub screen_capture_excluded: bool,
        pub anti_self_click_installed: bool,
    }

    struct HookGuard {
        hook: HHOOK,
        stopped: Arc<AtomicBool>,
    }

    impl Drop for HookGuard {
        fn drop(&mut self) {
            self.stopped.store(true, Ordering::Release);
            if !self.hook.is_null() {
                // SAFETY: `self.hook` was installed on this thread by `SetWindowsHookExW`.
                unsafe { UnhookWindowsHookEx(self.hook) };
            }
        }
    }

    struct WinMouseHookHandle {
        stopped: Arc<AtomicBool>,
        thread_id: u32,
        hook_thread: Option<JoinHandle<()>>,
    }

    /// Owns the Windows `WH_MOUSE_LL` anti-self-click hook thread for the floating `live-pill`.
    #[derive(Default)]
    pub struct WinLivePillMonitor {
        hook: Mutex<Option<WinMouseHookHandle>>,
    }

    unsafe extern "system" fn anti_self_click_mouse_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 && lparam != 0 {
            let msg = wparam as u32;
            if is_mouse_action_message(msg) {
                // SAFETY: `lparam` points to a valid `MSLLHOOKSTRUCT` for `WH_MOUSE_LL`.
                let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
                let injected = (info.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED)) != 0;
                if injected && info.dwExtraInfo == SYNTHETIC_EVENT_EXTRA_INFO {
                    let raw_hwnd = TARGET_HWND.load(Ordering::Acquire);
                    let mut visible = false;
                    let mut pill_rect = None;
                    if raw_hwnd != 0 {
                        let hwnd = raw_hwnd as HWND;
                        let mut rect = RECT {
                            left: 0,
                            top: 0,
                            right: 0,
                            bottom: 0,
                        };
                        // SAFETY: Win32 returns 0 cleanly if `hwnd` became stale.
                        visible = unsafe { IsWindowVisible(hwnd) != 0 };
                        if visible && unsafe { GetWindowRect(hwnd, &mut rect) != 0 } {
                            pill_rect = Some(ScreenRect {
                                left: rect.left,
                                top: rect.top,
                                right: rect.right,
                                bottom: rect.bottom,
                            });
                        }
                    }
                    // `WH_MOUSE_LL` runs sequentially on the single hook thread.
                    let mut suppressed = SUPPRESSED_BUTTONS.load(Ordering::Relaxed);
                    let drop_ev = decide_injected_mouse_event(
                        &mut suppressed,
                        pill_rect,
                        visible,
                        msg,
                        info.pt.x,
                        info.pt.y,
                        info.flags,
                        info.dwExtraInfo,
                    );
                    SUPPRESSED_BUTTONS.store(suppressed, Ordering::Relaxed);
                    if drop_ev {
                        return 1;
                    }
                }
            }
        }
        // SAFETY: pass non-blocked events along the Windows low-level mouse hook chain.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    impl WinLivePillMonitor {
        /// Tracks `hwnd` and ensures the `WH_MOUSE_LL` anti-self-click hook is installed.
        /// Returns `true` only when the low-level mouse hook is actively running.
        pub fn ensure_installed(&self, hwnd: HWND) -> bool {
            let Ok(mut slot) = self.hook.lock() else {
                TARGET_HWND.store(0, Ordering::Release);
                SUPPRESSED_BUTTONS.store(0, Ordering::Release);
                return false;
            };
            if hwnd.is_null() {
                TARGET_HWND.store(0, Ordering::Release);
                SUPPRESSED_BUTTONS.store(0, Ordering::Release);
                return false;
            }
            if let Some(existing) = slot.as_ref()
                && !existing.stopped.load(Ordering::Acquire)
            {
                TARGET_HWND.store(hwnd as isize, Ordering::Release);
                return true;
            }
            let stopped = Arc::new(AtomicBool::new(false));
            let stopped_worker = Arc::clone(&stopped);
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, ()>>(1);
            let hook_thread = std::thread::spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: creates this thread's Win32 message queue before sharing `tid`.
                unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
                // SAFETY: installs process-global low-level mouse hook serviced by this loop.
                let hook: HHOOK = unsafe {
                    SetWindowsHookExW(
                        WH_MOUSE_LL,
                        Some(anti_self_click_mouse_proc),
                        std::ptr::null_mut(),
                        0,
                    )
                };
                if hook.is_null() {
                    stopped_worker.store(true, Ordering::Release);
                    let _ = ready_tx.send(Err(()));
                    return;
                }
                let _guard = HookGuard {
                    hook,
                    stopped: Arc::clone(&stopped_worker),
                };
                // SAFETY: reads this thread's Win32 thread ID so `remove()` can post `WM_QUIT`.
                let tid = unsafe { GetCurrentThreadId() };
                let _ = ready_tx.send(Ok(tid));
                while !stopped_worker.load(Ordering::Acquire) {
                    // SAFETY: standard Win32 message pump for low-level hooks.
                    let res = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
                    if res <= 0 {
                        break;
                    }
                }
            });

            match ready_rx.recv() {
                Ok(Ok(thread_id)) => {
                    TARGET_HWND.store(hwnd as isize, Ordering::Release);
                    *slot = Some(WinMouseHookHandle {
                        stopped,
                        thread_id,
                        hook_thread: Some(hook_thread),
                    });
                    true
                }
                Ok(Err(())) | Err(_) => {
                    TARGET_HWND.store(0, Ordering::Release);
                    SUPPRESSED_BUTTONS.store(0, Ordering::Release);
                    stopped.store(true, Ordering::Release);
                    let _ = hook_thread.join();
                    false
                }
            }
        }

        /// Clears the tracked `HWND` when the pill hides while keeping the hook ready for re-show.
        pub fn clear_target(&self) {
            if let Ok(_guard) = self.hook.lock() {
                TARGET_HWND.store(0, Ordering::Release);
                SUPPRESSED_BUTTONS.store(0, Ordering::Release);
            }
        }

        /// Clears the tracked `HWND`, unhooks `WH_MOUSE_LL`, and joins the hook thread.
        pub fn remove(&self) {
            let handle = self.hook.lock().ok().and_then(|mut slot| {
                TARGET_HWND.store(0, Ordering::Release);
                SUPPRESSED_BUTTONS.store(0, Ordering::Release);
                slot.take()
            });
            if let Some(mut running) = handle {
                running.stopped.store(true, Ordering::Release);
                // SAFETY: posts `WM_QUIT` to wake `GetMessageW` on the hook thread.
                unsafe { PostThreadMessageW(running.thread_id, WM_QUIT, 0, 0) };
                if let Some(thread) = running.hook_thread.take()
                    && thread.thread().id() != std::thread::current().id()
                {
                    let _ = thread.join();
                }
            }
        }
    }

    impl Drop for WinLivePillMonitor {
        fn drop(&mut self) {
            self.remove();
        }
    }

    pub fn configure_window(
        window: &WebviewWindow,
        monitor: &WinLivePillMonitor,
    ) -> Result<WinPanelStatus, &'static str> {
        let hwnd = window.hwnd().map_err(|_| "unavailable")?.0 as HWND;
        // SAFETY: `hwnd` is a valid top-level window handle owned by Tauri on the main thread.
        unsafe {
            let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, apply_live_pill_ex_style(current));
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED;
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
            let excluded = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
            let anti_self_click_installed = monitor.ensure_installed(hwnd);
            if !anti_self_click_installed {
                tracing::warn!("live_pill: Windows WH_MOUSE_LL anti-self-click hook inactive");
            }
            Ok(WinPanelStatus {
                non_activating: true,
                screen_capture_excluded: excluded,
                anti_self_click_installed,
            })
        }
    }

    pub fn show_no_activate(
        window: &WebviewWindow,
        monitor: &WinLivePillMonitor,
        anti_self_click_installed: bool,
    ) -> bool {
        if let Ok(hwnd) = window.hwnd() {
            let hwnd = hwnd.0 as HWND;
            // SAFETY: `hwnd` is a valid top-level window handle owned by Tauri on the main thread.
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
            }
            return monitor.ensure_installed(hwnd);
        }
        let _ = window.show();
        anti_self_click_installed
    }

    /// Temporarily clears `WS_EX_NOACTIVATE`, focuses `live-pill`, and returns the prior foreground `HWND`.
    pub fn activate_for_keyboard(window: &WebviewWindow) -> Option<isize> {
        let hwnd = window.hwnd().ok()?.0 as HWND;
        // SAFETY: `hwnd` is a valid top-level window handle owned by Tauri on the main thread.
        unsafe {
            let previous = GetForegroundWindow();
            let prev_raw = (!previous.is_null() && previous != hwnd).then_some(previous as isize);
            let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next = apply_live_pill_focusable_ex_style(current);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_SHOWWINDOW;
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            prev_raw
        }
    }

    /// Restores `WS_EX_NOACTIVATE` and optionally returns foreground focus to a live `previous_hwnd`.
    pub fn restore_non_activating(window: &WebviewWindow, previous_hwnd: Option<isize>) {
        if let Ok(hwnd) = window.hwnd() {
            let hwnd = hwnd.0 as HWND;
            // SAFETY: `hwnd` is a valid top-level window handle owned by Tauri on the main thread.
            unsafe {
                let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, apply_live_pill_ex_style(current));
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED;
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
                if let Some(prev) = previous_hwnd
                    && prev != 0
                    && IsWindow(prev as HWND) != 0
                {
                    SetForegroundWindow(prev as HWND);
                }
            }
        }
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
        assert_ne!(updated & 0x0008_0000, 0);
        assert_eq!(updated & (EX_STYLE_APPWINDOW as isize), 0);

        let focusable = apply_live_pill_focusable_ex_style(updated);
        assert_eq!(focusable & (EX_STYLE_NOACTIVATE as isize), 0);
        assert_eq!(focusable & (EX_STYLE_APPWINDOW as isize), 0);
        assert_ne!(focusable & (EX_STYLE_TOPMOST as isize), 0);
        assert_ne!(focusable & (EX_STYLE_TOOLWINDOW as isize), 0);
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

    #[test]
    fn injected_mouse_filter_blocks_orbyn_clicks_and_preserves_external_drag_release() {
        let rect = Some(ScreenRect {
            left: 400,
            top: 40,
            right: 856,
            bottom: 192,
        });
        let mut suppressed = 0u8;
        let tag = SYNTHETIC_EVENT_EXTRA_INFO;
        let inj = LLMHF_INJECTED_FLAG;

        // Orbyn synthetic left-click down inside pill is dropped, as is its paired up.
        assert!(decide_injected_mouse_event(
            &mut suppressed,
            rect,
            true,
            WM_LBUTTONDOWN_MSG,
            600,
            100,
            inj,
            tag
        ));
        assert!(decide_injected_mouse_event(
            &mut suppressed,
            rect,
            true,
            WM_LBUTTONUP_MSG,
            600,
            100,
            inj,
            tag
        ));
        assert_eq!(suppressed, 0);

        // Injected drag started OUTSIDE the pill and released OVER the pill must NOT drop UP.
        assert!(!decide_injected_mouse_event(
            &mut suppressed,
            rect,
            true,
            WM_LBUTTONDOWN_MSG,
            100,
            100,
            inj,
            tag
        ));
        assert!(!decide_injected_mouse_event(
            &mut suppressed,
            rect,
            true,
            WM_LBUTTONUP_MSG,
            600,
            100,
            inj,
            tag
        ));

        // Lower-IL injected wheel over pill is dropped.
        assert!(decide_injected_mouse_event(
            &mut suppressed,
            rect,
            true,
            WM_MOUSEWHEEL_MSG,
            600,
            100,
            LLMHF_LOWER_IL_INJECTED_FLAG,
            tag
        ));

        // Physical clicks, foreign/RDP injected clicks, mouse moves, hidden pill, and missing rect pass.
        for (r, vis, msg, flags, extra) in [
            (rect, true, WM_LBUTTONDOWN_MSG, 0, 0),
            (rect, true, WM_LBUTTONDOWN_MSG, inj, 0),
            (rect, true, WM_MOUSEMOVE_MSG, inj, tag),
            (rect, false, WM_LBUTTONDOWN_MSG, inj, tag),
            (None, true, WM_LBUTTONDOWN_MSG, inj, tag),
        ] {
            assert!(!decide_injected_mouse_event(
                &mut suppressed,
                r,
                vis,
                msg,
                600,
                100,
                flags,
                extra
            ));
        }
    }
}
