//! Native Windows physical input hooks (`WH_MOUSE_LL` + `WH_KEYBOARD_LL`).
//!
//! Installed on a dedicated Win32 message-loop thread ONLY while Computer Use is actively
//! executing. Callbacks are strictly lock-free (dispatched through a hook-thread-local
//! `mpsc::Sender` so Windows never triggers `LowLevelHooksTimeout`), ignore synthetic events
//! (`LLMHF_INJECTED` / `LLKHF_INJECTED` or `ORBYN_SYNTHETIC_EVENT_TAG`), filter `Esc` autorepeat,
//! convert physical coordinates via monitor DPI off-hook, and cleanly unhook + join on stop/drop.

#![cfg(windows)]

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Instant;

use orbyn_contracts::ORBYN_SYNTHETIC_EVENT_TAG;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_MOUSEMOVE, WM_QUIT,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows_sys::core::{s, w};

use super::held_keys::{HeldInputRelease, HeldKey};
use super::state::{PhysicalInputMonitorState, PointerPos, SafetyEvent};

const MDT_EFFECTIVE_DPI: i32 = 0;
const SYNTHETIC_EXTRA_INFO: usize = ORBYN_SYNTHETIC_EVENT_TAG as usize;

#[derive(Clone, Copy)]
enum RawHookEvent {
    SyntheticMouseMove {
        pt: POINT,
    },
    MouseMove {
        pt: POINT,
        at_ms: u64,
    },
    SyntheticKey {
        vk_code: u16,
        is_up: bool,
    },
    KeyDown {
        vk_code: u16,
        is_escape: bool,
        at_ms: u64,
    },
}

struct HookCallbackState {
    raw_tx: Sender<RawHookEvent>,
    clock: Arc<Instant>,
    stopped: Arc<AtomicBool>,
    esc_down: Cell<bool>,
}

thread_local! {
    static HOOK_CTX: RefCell<Option<HookCallbackState>> = const { RefCell::new(None) };
}

struct ThreadLocalCtxGuard;
impl Drop for ThreadLocalCtxGuard {
    fn drop(&mut self) {
        let _ = HOOK_CTX.try_with(|c| {
            if let Ok(mut guard) = c.try_borrow_mut() {
                *guard = None;
            }
        });
    }
}

fn is_synthetic_mouse(flags: u32, extra_info: usize) -> bool {
    (flags & LLMHF_INJECTED) != 0 || extra_info == SYNTHETIC_EXTRA_INFO
}

fn is_synthetic_key(flags: u32, extra_info: usize) -> bool {
    (flags & LLKHF_INJECTED) != 0 || extra_info == SYNTHETIC_EXTRA_INFO
}

fn with_hook_ctx(f: impl FnOnce(&HookCallbackState)) {
    let _ = HOOK_CTX.try_with(|cell| {
        if let Ok(guard) = cell.try_borrow()
            && let Some(ctx) = guard.as_ref()
            && !ctx.stopped.load(Ordering::Acquire)
        {
            f(ctx);
        }
    });
}

/// Resolves the DPI scale factor for a physical screen point via `GetDpiForMonitor` (shcore.dll),
/// falling back to `GetDpiForSystem` (user32.dll) and finally 96 DPI (1.0 scale).
fn dpi_scale_for_point(pt: POINT) -> f64 {
    type GetDpiForMonitorFn = unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> i32;
    type GetDpiForSystemFn = unsafe extern "system" fn() -> u32;

    static GET_DPI_FOR_MONITOR: OnceLock<Option<GetDpiForMonitorFn>> = OnceLock::new();
    static GET_DPI_FOR_SYSTEM: OnceLock<Option<GetDpiForSystemFn>> = OnceLock::new();

    let monitor_fn = *GET_DPI_FOR_MONITOR.get_or_init(|| {
        // SAFETY: loads system `shcore.dll` and resolves `GetDpiForMonitor` if available.
        unsafe {
            let module = LoadLibraryW(w!("shcore.dll"));
            if module.is_null() {
                return None;
            }
            let proc = GetProcAddress(module, s!("GetDpiForMonitor"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                GetDpiForMonitorFn,
            >(proc))
        }
    });

    if let Some(get_dpi_for_monitor) = monitor_fn {
        // SAFETY: `MonitorFromPoint` returns a valid monitor handle or null.
        let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
        if !monitor.is_null() {
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            // SAFETY: `monitor` is valid and `dpi_x`/`dpi_y` are writable out-pointers.
            let hr =
                unsafe { get_dpi_for_monitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
            if hr == 0 && dpi_x > 0 {
                return f64::from(dpi_x) / 96.0;
            }
        }
    }

    let system_fn = *GET_DPI_FOR_SYSTEM.get_or_init(|| {
        // SAFETY: resolves `GetDpiForSystem` from already-loaded `user32.dll`.
        unsafe {
            let module = GetModuleHandleW(w!("user32.dll"));
            if module.is_null() {
                return None;
            }
            let proc = GetProcAddress(module, s!("GetDpiForSystem"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                GetDpiForSystemFn,
            >(proc))
        }
    });

    if let Some(get_dpi_for_system) = system_fn {
        // SAFETY: `GetDpiForSystem` takes no arguments and returns the system DPI.
        let dpi = unsafe { get_dpi_for_system() };
        if dpi > 0 {
            return f64::from(dpi) / 96.0;
        }
    }

    1.0
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam as u32 == WM_MOUSEMOVE && lparam != 0 {
        // SAFETY: `lparam` points to a valid `MSLLHOOKSTRUCT` for `WH_MOUSE_LL`.
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let synthetic = is_synthetic_mouse(info.flags, info.dwExtraInfo);
        let pt = info.pt;
        with_hook_ctx(|ctx| {
            let ev = if synthetic {
                RawHookEvent::SyntheticMouseMove { pt }
            } else {
                RawHookEvent::MouseMove {
                    pt,
                    at_ms: ctx.clock.elapsed().as_millis() as u64,
                }
            };
            let _ = ctx.raw_tx.send(ev);
        });
    }
    // SAFETY: always pass the event along the Windows hook chain.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam != 0 {
        // SAFETY: `lparam` points to a valid `KBDLLHOOKSTRUCT` for `WH_KEYBOARD_LL`.
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let (key_code, msg) = (info.vkCode as u16, wparam as u32);
        let (is_down, is_up) = (
            matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN),
            matches!(msg, WM_KEYUP | WM_SYSKEYUP),
        );
        if is_synthetic_key(info.flags, info.dwExtraInfo) {
            if info.dwExtraInfo == SYNTHETIC_EXTRA_INFO && (is_down || is_up) {
                with_hook_ctx(|ctx| {
                    let _ = ctx.raw_tx.send(RawHookEvent::SyntheticKey {
                        vk_code: key_code,
                        is_up,
                    });
                });
            }
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        let is_escape = key_code == VK_ESCAPE;
        with_hook_ctx(|ctx| {
            if is_up && is_escape {
                ctx.esc_down.set(false);
            } else if is_down && !(is_escape && ctx.esc_down.replace(true)) {
                let at_ms = ctx.clock.elapsed().as_millis() as u64;
                let _ = ctx.raw_tx.send(RawHookEvent::KeyDown {
                    vk_code: key_code,
                    is_escape,
                    at_ms,
                });
            }
        });
    }
    // SAFETY: always pass the event along the Windows hook chain.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn process_raw_event(
    raw: RawHookEvent,
    state: &Mutex<PhysicalInputMonitorState>,
    held: &HeldInputRelease,
    scale_fn: impl Fn(POINT) -> f64,
) -> Option<SafetyEvent> {
    match raw {
        RawHookEvent::SyntheticMouseMove { pt } => {
            let s = scale_fn(pt);
            if let Ok(mut g) = state.lock() {
                g.advance_anchor(PointerPos {
                    x: f64::from(pt.x) / s,
                    y: f64::from(pt.y) / s,
                });
            }
            None
        }
        RawHookEvent::MouseMove { pt, at_ms } => {
            let s = scale_fn(pt);
            let pos = PointerPos {
                x: f64::from(pt.x) / s,
                y: f64::from(pt.y) / s,
            };
            state
                .lock()
                .ok()
                .and_then(|mut g| g.on_pointer_move(pos, at_ms))
        }
        RawHookEvent::SyntheticKey { vk_code, is_up } => {
            let key = HeldKey::from_windows_vk(vk_code);
            if is_up {
                held.mark_up(key);
            } else {
                held.mark_down(key);
            }
            None
        }
        RawHookEvent::KeyDown {
            vk_code,
            is_escape,
            at_ms,
        } => state
            .lock()
            .ok()
            .and_then(|mut g| g.on_key_press(vk_code, is_escape, at_ms)),
    }
}

/// Active Windows low-level hook handle; unhooks and joins its threads on `Drop`.
pub struct WinInputHook {
    stopped: Arc<AtomicBool>,
    thread_id: u32,
    hook_thread: Mutex<Option<JoinHandle<()>>>,
    dispatcher_thread: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for WinInputHook {
    fn drop(&mut self) {
        self.stop();
    }
}

impl WinInputHook {
    pub fn start(
        state: Arc<Mutex<PhysicalInputMonitorState>>,
        held: Arc<HeldInputRelease>,
        clock: Arc<Instant>,
        on_event: Arc<dyn Fn(SafetyEvent) + Send + Sync>,
    ) -> Result<Option<Self>, String> {
        let (raw_tx, raw_rx) = mpsc::channel::<RawHookEvent>();
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped_disp = Arc::clone(&stopped);
        let dispatcher_thread = std::thread::spawn(move || {
            for raw in raw_rx {
                if stopped_disp.load(Ordering::Acquire) {
                    break;
                }
                if let Some(ev) = process_raw_event(raw, &state, &held, dpi_scale_for_point) {
                    on_event(ev);
                }
            }
        });

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let stopped_worker = Arc::clone(&stopped);
        let hook_thread = std::thread::spawn(move || {
            let mut msg = MSG::default();
            // Force creation of this thread's Win32 message queue BEFORE sending `tid` so
            // `PostThreadMessageW(tid, WM_QUIT, 0, 0)` can never fail with ERROR_INVALID_THREAD_ID.
            // SAFETY: `msg` is a valid writable `MSG` struct; `PM_NOREMOVE` creates the queue.
            unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
            let _ctx_guard = ThreadLocalCtxGuard;
            HOOK_CTX.with(|c| {
                *c.borrow_mut() = Some(HookCallbackState {
                    raw_tx,
                    clock,
                    stopped: Arc::clone(&stopped_worker),
                    esc_down: Cell::new(false),
                });
            });

            // SAFETY: installs process-global low-level hooks serviced by this thread's message loop.
            let mouse_hook: HHOOK = unsafe {
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), std::ptr::null_mut(), 0)
            };
            let kb_hook: HHOOK = unsafe {
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), std::ptr::null_mut(), 0)
            };
            if mouse_hook.is_null() || kb_hook.is_null() {
                if !mouse_hook.is_null() {
                    unsafe { UnhookWindowsHookEx(mouse_hook) };
                }
                if !kb_hook.is_null() {
                    unsafe { UnhookWindowsHookEx(kb_hook) };
                }
                let _ = ready_tx.send(Err("SetWindowsHookExW failed".to_owned()));
                return;
            }

            // SAFETY: reads this thread's Win32 thread ID so `stop()` can post `WM_QUIT`.
            let tid = unsafe { GetCurrentThreadId() };
            let _ = ready_tx.send(Ok(tid));

            while !stopped_worker.load(Ordering::Acquire) {
                // SAFETY: standard Win32 message pump for low-level hooks.
                let res = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
                if res <= 0 {
                    break;
                }
            }

            // SAFETY: unhooks both hooks before exiting the thread.
            unsafe {
                UnhookWindowsHookEx(mouse_hook);
                UnhookWindowsHookEx(kb_hook);
            }
        });

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Some(Self {
                stopped,
                thread_id,
                hook_thread: Mutex::new(Some(hook_thread)),
                dispatcher_thread: Mutex::new(Some(dispatcher_thread)),
            })),
            Ok(Err(_)) | Err(_) => {
                stopped.store(true, Ordering::Release);
                let _ = hook_thread.join();
                let _ = dispatcher_thread.join();
                Ok(None)
            }
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        // SAFETY: posts `WM_QUIT` to wake `GetMessageW` on our hook thread.
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Ok(mut guard) = self.hook_thread.lock()
            && let Some(handle) = guard.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
        if let Ok(mut guard) = self.dispatcher_thread.lock()
            && let Some(handle) = guard.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer_safety::state::ExecutionPhase;

    #[test]
    fn synthetic_events_are_ignored_and_track_anchor_and_held_keys() {
        assert!(
            is_synthetic_mouse(LLMHF_INJECTED, 0)
                && is_synthetic_mouse(0, SYNTHETIC_EXTRA_INFO)
                && !is_synthetic_mouse(0, 0)
        );
        assert!(
            is_synthetic_key(LLKHF_INJECTED, 0)
                && is_synthetic_key(0, SYNTHETIC_EXTRA_INFO)
                && !is_synthetic_key(0, 0)
        );

        let state = Mutex::new(PhysicalInputMonitorState::new());
        state
            .lock()
            .unwrap()
            .start(Some(PointerPos { x: 0.0, y: 0.0 }));
        let held = HeldInputRelease::default();
        assert_eq!(
            process_raw_event(
                RawHookEvent::SyntheticMouseMove {
                    pt: POINT { x: 500, y: 200 }
                },
                &state,
                &held,
                |_| 1.0
            ),
            None
        );
        assert_eq!(
            process_raw_event(
                RawHookEvent::SyntheticKey {
                    vk_code: 0x11,
                    is_up: false
                },
                &state,
                &held,
                |_| 1.0
            ),
            None
        );
        assert_eq!(held.held_keys(), vec![HeldKey::Ctrl]);
        assert_eq!(state.lock().unwrap().phase(), ExecutionPhase::Running);
        assert_eq!(
            process_raw_event(
                RawHookEvent::SyntheticKey {
                    vk_code: 0x11,
                    is_up: true
                },
                &state,
                &held,
                |_| 1.0
            ),
            None
        );
        assert_eq!(held.count(), 0);
        assert!(matches!(
            process_raw_event(
                RawHookEvent::MouseMove {
                    pt: POINT { x: 540, y: 200 },
                    at_ms: 100
                },
                &state,
                &held,
                |_| 1.0
            ),
            Some(SafetyEvent::PausedByHuman { .. })
        ));
    }
}
