//! Native Windows physical input hooks (`WH_MOUSE_LL` + `WH_KEYBOARD_LL`).
//!
//! Installed on a dedicated Win32 message-loop thread ONLY while Computer Use is actively
//! executing, converts physical mouse coordinates to logical pixels via monitor DPI, filters
//! `Esc` key autorepeat, uses generation-keyed global slot ownership so a late `Drop` never
//! clears a newer hook, and cleanly unhooks + joins both threads on pause, abort, stop, or drop.

#![cfg(windows)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Instant;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_MOUSEMOVE, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows_sys::core::{s, w};

use super::state::{PhysicalInputMonitorState, PointerPos, SafetyEvent};

const MDT_EFFECTIVE_DPI: i32 = 0;

struct HookSlot {
    generation: u64,
    state: Arc<Mutex<PhysicalInputMonitorState>>,
    events_tx: Sender<SafetyEvent>,
    clock: Arc<Instant>,
    stopped: Arc<AtomicBool>,
    esc_down: AtomicBool,
}

fn active_slot() -> &'static Mutex<Option<HookSlot>> {
    static SLOT: OnceLock<Mutex<Option<HookSlot>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn next_slot_generation() -> u64 {
    static GEN: AtomicU64 = AtomicU64::new(1);
    GEN.fetch_add(1, Ordering::SeqCst)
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
        let scale = dpi_scale_for_point(info.pt);
        let pos = PointerPos {
            x: f64::from(info.pt.x) / scale,
            y: f64::from(info.pt.y) / scale,
        };
        if let Ok(slot_guard) = active_slot().lock()
            && let Some(slot) = slot_guard.as_ref()
            && !slot.stopped.load(Ordering::Acquire)
        {
            let now_ms = slot.clock.elapsed().as_millis() as u64;
            if let Some(ev) = slot
                .state
                .lock()
                .ok()
                .and_then(|mut s| s.on_pointer_move(pos, now_ms))
            {
                let _ = slot.events_tx.send(ev);
            }
        }
    }
    // SAFETY: always pass the event along the Windows hook chain.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam != 0 {
        // SAFETY: `lparam` points to a valid `KBDLLHOOKSTRUCT` for `WH_KEYBOARD_LL`.
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let key_code = info.vkCode as u16;
        let is_escape = key_code == VK_ESCAPE;
        let msg = wparam as u32;

        if matches!(msg, WM_KEYUP | WM_SYSKEYUP) && is_escape {
            if let Ok(slot_guard) = active_slot().lock()
                && let Some(slot) = slot_guard.as_ref()
            {
                slot.esc_down.store(false, Ordering::SeqCst);
            }
        } else if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN)
            && let Ok(slot_guard) = active_slot().lock()
            && let Some(slot) = slot_guard.as_ref()
            && !slot.stopped.load(Ordering::Acquire)
        {
            // Filter OS keyboard autorepeat for Esc so holding Esc never triggers false double-Esc.
            if is_escape && slot.esc_down.swap(true, Ordering::SeqCst) {
                return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
            }
            let now_ms = slot.clock.elapsed().as_millis() as u64;
            if let Some(ev) = slot
                .state
                .lock()
                .ok()
                .and_then(|mut s| s.on_key_press(key_code, is_escape, now_ms))
            {
                let _ = slot.events_tx.send(ev);
            }
        }
    }
    // SAFETY: always pass the event along the Windows hook chain.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Active Windows low-level hook handle; unhooks and joins its threads on `Drop`.
pub struct WinInputHook {
    generation: u64,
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
        clock: Arc<Instant>,
        on_event: Arc<dyn Fn(SafetyEvent) + Send + Sync>,
    ) -> Result<Option<Self>, String> {
        let (events_tx, events_rx) = mpsc::channel::<SafetyEvent>();
        let dispatcher_thread = std::thread::spawn(move || {
            for event in events_rx {
                on_event(event);
            }
        });

        let generation = next_slot_generation();
        let stopped = Arc::new(AtomicBool::new(false));
        if let Ok(mut slot) = active_slot().lock() {
            *slot = Some(HookSlot {
                generation,
                state,
                events_tx,
                clock,
                stopped: Arc::clone(&stopped),
                esc_down: AtomicBool::new(false),
            });
        }

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let stopped_worker = Arc::clone(&stopped);
        let hook_thread = std::thread::spawn(move || {
            let mut msg = MSG::default();
            // Force creation of this thread's Win32 message queue BEFORE sending `tid` so
            // `PostThreadMessageW(tid, WM_QUIT, 0, 0)` can never fail with ERROR_INVALID_THREAD_ID.
            // SAFETY: `msg` is a valid writable `MSG` struct; `PM_NOREMOVE` creates the queue.
            unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };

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
                generation,
                stopped,
                thread_id,
                hook_thread: Mutex::new(Some(hook_thread)),
                dispatcher_thread: Mutex::new(Some(dispatcher_thread)),
            })),
            Ok(Err(_)) | Err(_) => {
                if let Ok(mut slot) = active_slot().lock()
                    && slot.as_ref().is_some_and(|s| s.generation == generation)
                {
                    *slot = None;
                }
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
        // Only clear `active_slot` if it still belongs to our generation, dropping `events_tx`
        // so the dispatcher thread exits cleanly.
        if let Ok(mut slot) = active_slot().lock()
            && slot
                .as_ref()
                .is_some_and(|s| s.generation == self.generation)
        {
            *slot = None;
        }
        if let Ok(mut guard) = self.dispatcher_thread.lock()
            && let Some(handle) = guard.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
    }
}
