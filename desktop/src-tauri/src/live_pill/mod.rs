//! Always-on-top non-activating floating pill (`live-pill`) lifecycle, bounds, and typed IPC.
//!
//! Creates a borderless, transparent, non-activating floating window at
//! `WebviewUrl::App("index.html#/live-pill")` that stays visible across spaces without stealing
//! focus, is excluded from `window-state.json` and screen capture, and tears down cleanly on
//! `orbynd` restart and `RunEvent::Exit`.

pub mod focus;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod types;
#[cfg(any(windows, test))]
pub mod windows;

use std::sync::Mutex;

use tauri::webview::WebviewWindowBuilder;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow};

pub use self::focus::{on_window_blur, release_keyboard_focus};
pub use self::types::{
    FocusRelease, KeyboardFocusState, LivePillAction, LivePillBoundsInput, LivePillMode,
    LivePillShowOptions, LivePillStateSnapshot, LivePillSyncPayload, LogicalBounds,
    ShowFocusAction, focus_release_for_action, resolve_restore_target,
};

/// Window label for the always-on-top floating pill.
pub const LIVE_PILL_WINDOW: &str = "live-pill";

/// Tauri event emitted whenever `live-pill` visibility, mode, or bounds change.
pub const LIVE_PILL_STATE_EVENT: &str = "live-pill://state";

/// Tauri event emitted strictly from `"main"` to `"live-pill"` via `live_pill_sync`.
pub const LIVE_PILL_SYNC_EVENT: &str = "live-pill://sync";

/// Tauri event emitted strictly from `"live-pill"` to `"main"` via `live_pill_action`.
pub const LIVE_PILL_ACTION_EVENT: &str = "live-pill://action";

const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";

const MIN_WIDTH: f64 = 180.0;
const MAX_WIDTH: f64 = 640.0;
const MIN_HEIGHT: f64 = 44.0;
const MAX_HEIGHT: f64 = 360.0;
pub(super) const TOP_MARGIN_PX: f64 = 44.0;
const EDGE_MARGIN_PX: f64 = 12.0;

/// Managed Tauri state for the floating `live-pill` window.
#[derive(Default)]
pub struct LivePill {
    snapshot: Mutex<LivePillStateSnapshot>,
    keyboard_focus: Mutex<KeyboardFocusState>,
    #[cfg(target_os = "macos")]
    mac_monitor: macos::MacLivePillMonitor,
    #[cfg(windows)]
    win_monitor: windows::native::WinLivePillMonitor,
}

/// Returns the default logical `(width, height)` for each compact/expanded pill mode.
pub fn preset_size_for_mode(mode: LivePillMode) -> (f64, f64) {
    match mode {
        LivePillMode::Ready => (348.0, 56.0),
        LivePillMode::Voice => (432.0, 64.0),
        LivePillMode::Approval => (456.0, 152.0),
    }
}

/// Clamps requested pill dimensions into safe finite bounds.
pub fn clamp_pill_size(width: f64, height: f64) -> (f64, f64) {
    let w = if width.is_finite() {
        width.clamp(MIN_WIDTH, MAX_WIDTH)
    } else {
        preset_size_for_mode(LivePillMode::Ready).0
    };
    let h = if height.is_finite() {
        height.clamp(MIN_HEIGHT, MAX_HEIGHT)
    } else {
        preset_size_for_mode(LivePillMode::Ready).1
    };
    (w, h)
}

/// Places the pill near top-center of the active display (Skydive-style).
pub fn top_center_position_in_bounds(
    monitor: LogicalBounds,
    width: f64,
    height: f64,
) -> (f64, f64) {
    let min_x = monitor.x + EDGE_MARGIN_PX;
    let max_x = (monitor.x + monitor.width - width - EDGE_MARGIN_PX).max(min_x);
    let x = (monitor.x + (monitor.width - width) / 2.0).clamp(min_x, max_x);
    let min_y = monitor.y + EDGE_MARGIN_PX;
    let max_y = (monitor.y + monitor.height - height - EDGE_MARGIN_PX).max(min_y);
    let y = (monitor.y + TOP_MARGIN_PX).clamp(min_y, max_y);
    (x, y)
}

/// Adjusts `x` so resizing between compact and expanded modes keeps the pill horizontally centered
/// around its previous midpoint while staying inside the display's logical bounds.
pub fn recenter_horizontal_for_resize(
    current_x: f64,
    old_width: f64,
    new_width: f64,
    monitor: LogicalBounds,
) -> f64 {
    let center = current_x + old_width / 2.0;
    let min_x = monitor.x + EDGE_MARGIN_PX;
    let max_x = (monitor.x + monitor.width - new_width - EDGE_MARGIN_PX).max(min_x);
    (center - new_width / 2.0).clamp(min_x, max_x)
}

/// Target bundled app URL for the floating pill route.
pub fn live_pill_target_url() -> WebviewUrl {
    WebviewUrl::App("index.html#/live-pill".into())
}

fn active_monitor_bounds(app: &AppHandle) -> LogicalBounds {
    let monitor = app
        .get_webview_window(LIVE_PILL_WINDOW)
        .and_then(|win| win.current_monitor().ok().flatten())
        .or_else(|| {
            app.get_webview_window("main")
                .and_then(|win| win.current_monitor().ok().flatten())
        })
        .or_else(|| app.primary_monitor().ok().flatten());
    monitor
        .map(|m| {
            let scale = m.scale_factor();
            let pos = m.position();
            let size = m.size();
            LogicalBounds {
                x: f64::from(pos.x) / scale,
                y: f64::from(pos.y) / scale,
                width: f64::from(size.width) / scale,
                height: f64::from(size.height) / scale,
            }
        })
        .unwrap_or(LogicalBounds {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        })
}

fn read_window_logical_position(window: &WebviewWindow) -> Option<(f64, f64)> {
    let pos = window.outer_position().ok()?;
    let scale = window
        .scale_factor()
        .ok()
        .filter(|s| *s > 0.0)
        .unwrap_or(1.0);
    Some((f64::from(pos.x) / scale, f64::from(pos.y) / scale))
}

pub(super) fn emit_state(app: &AppHandle, snapshot: &LivePillStateSnapshot) {
    let _ = app.emit_to(LIVE_PILL_WINDOW, LIVE_PILL_STATE_EVENT, snapshot);
    let _ = app.emit_to("main", LIVE_PILL_STATE_EVENT, snapshot);
}

fn apply_platform_window_config(
    app: &AppHandle,
    window: &WebviewWindow,
    snapshot: &mut LivePillStateSnapshot,
) {
    #[cfg(target_os = "macos")]
    {
        let pill = app.state::<LivePill>();
        if let Ok(status) = macos::configure_window(window, &pill.mac_monitor) {
            snapshot.non_activating = status.non_activating;
            snapshot.screen_capture_excluded = status.screen_capture_excluded;
            snapshot.anti_self_click_installed = status.anti_self_click_installed;
        }
    }
    #[cfg(windows)]
    {
        let pill = app.state::<LivePill>();
        if let Ok(status) = windows::native::configure_window(window, &pill.win_monitor) {
            snapshot.non_activating = status.non_activating;
            snapshot.screen_capture_excluded = status.screen_capture_excluded;
            snapshot.anti_self_click_installed = status.anti_self_click_installed;
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (app, window, snapshot);
    }
}

pub(super) fn show_window_no_activate(
    app: &AppHandle,
    window: &WebviewWindow,
    anti_self_click_installed: bool,
) -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        let pill = app.state::<LivePill>();
        Some(macos::show_no_activate(
            window,
            &pill.mac_monitor,
            anti_self_click_installed,
        ))
    }
    #[cfg(windows)]
    {
        let pill = app.state::<LivePill>();
        Some(windows::native::show_no_activate(
            window,
            &pill.win_monitor,
            anti_self_click_installed,
        ))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (app, anti_self_click_installed);
        let _ = window.show();
        None
    }
}

fn ensure_window(
    app: &AppHandle,
    width: f64,
    height: f64,
    x: f64,
    y: f64,
) -> tauri::Result<WebviewWindow> {
    if let Some(existing) = app.get_webview_window(LIVE_PILL_WINDOW) {
        return Ok(existing);
    }
    let mut builder = WebviewWindowBuilder::new(app, LIVE_PILL_WINDOW, live_pill_target_url())
        .title("Orbyn Live")
        .position(x, y)
        .inner_size(width, height)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .focusable(false)
        .focused(false)
        .background_color(tauri::window::Color(0, 0, 0, 0))
        .visible(false);

    #[cfg(any(target_os = "macos", windows))]
    {
        builder = builder.transparent(true);
    }

    crate::links::route_links(builder, app, LIVE_PILL_WINDOW).build()
}

fn show_on_main(
    app: &AppHandle,
    options: LivePillShowOptions,
) -> Result<LivePillStateSnapshot, &'static str> {
    let pill = app.state::<LivePill>();
    let existing = app.get_webview_window(LIVE_PILL_WINDOW);
    let live_pos = existing.as_ref().and_then(read_window_logical_position);
    let monitor = active_monitor_bounds(app);
    let (mode, width, height, x, y) = {
        let guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        let next_mode = options.mode.unwrap_or(guard.mode);
        let (default_w, default_h) = preset_size_for_mode(next_mode);
        let (w, h) = clamp_pill_size(
            options.width.unwrap_or(default_w),
            options.height.unwrap_or(default_h),
        );
        let (nx, ny) = if existing.is_some() && guard.visible {
            let (cur_x, cur_y) = live_pos.unwrap_or((guard.x, guard.y));
            let min_y = monitor.y + EDGE_MARGIN_PX;
            let max_y = (monitor.y + monitor.height - h - EDGE_MARGIN_PX).max(min_y);
            (
                recenter_horizontal_for_resize(cur_x, guard.width, w, monitor),
                cur_y.clamp(min_y, max_y),
            )
        } else {
            top_center_position_in_bounds(monitor, w, h)
        };
        (next_mode, w, h, nx, ny)
    };

    let window = ensure_window(app, width, height, x, y).map_err(|_| UNAVAILABLE)?;
    let _ = window.set_size(LogicalSize::new(width, height));
    let _ = window.set_position(LogicalPosition::new(x, y));

    let (focus_action, skip_config) = {
        let focus = pill.keyboard_focus.lock().map_err(|_| UNAVAILABLE)?;
        let action = focus.action_for_show(options.focus);
        (action, focus.should_skip_non_activating_config(action))
    };
    let snapshot = {
        let mut guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        if !guard.visible || !skip_config {
            apply_platform_window_config(app, &window, &mut guard);
        }
        guard.visible = true;
        guard.mode = mode;
        guard.x = x;
        guard.y = y;
        guard.width = width;
        guard.height = height;
        guard.clone()
    };

    focus::finish_show_focus(app, &window, focus_action, snapshot)
}

fn hide_on_main(app: &AppHandle) -> Result<LivePillStateSnapshot, &'static str> {
    let _ = release_keyboard_focus(app, true);
    #[cfg(windows)]
    app.state::<LivePill>().win_monitor.clear_target();
    if let Some(window) = app.get_webview_window(LIVE_PILL_WINDOW) {
        let _ = window.hide();
    }
    let snapshot = {
        let pill = app.state::<LivePill>();
        let mut guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        guard.visible = false;
        guard.keyboard_focused = false;
        guard.clone()
    };
    emit_state(app, &snapshot);
    Ok(snapshot)
}

fn set_bounds_on_main(
    app: &AppHandle,
    bounds: LivePillBoundsInput,
) -> Result<LivePillStateSnapshot, &'static str> {
    let existing = app.get_webview_window(LIVE_PILL_WINDOW);
    let live_pos = existing.as_ref().and_then(read_window_logical_position);
    let monitor = active_monitor_bounds(app);
    let (width, height) = clamp_pill_size(bounds.width, bounds.height);
    let pill = app.state::<LivePill>();
    let (x, y) = {
        let guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        let (cur_x, cur_y) = live_pos.unwrap_or((guard.x, guard.y));
        let min_x = monitor.x + EDGE_MARGIN_PX;
        let max_x = (monitor.x + monitor.width - width - EDGE_MARGIN_PX).max(min_x);
        let min_y = monitor.y + EDGE_MARGIN_PX;
        let max_y = (monitor.y + monitor.height - height - EDGE_MARGIN_PX).max(min_y);
        let nx = match bounds.x {
            Some(v) if v.is_finite() => v.clamp(min_x, max_x),
            _ => recenter_horizontal_for_resize(cur_x, guard.width, width, monitor),
        };
        let ny = match bounds.y {
            Some(v) if v.is_finite() => v.clamp(min_y, max_y),
            _ => cur_y.clamp(min_y, max_y),
        };
        (nx, ny)
    };

    if let Some(window) = existing {
        let _ = window.set_size(LogicalSize::new(width, height));
        let _ = window.set_position(LogicalPosition::new(x, y));
    }

    let snapshot = {
        let mut guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        guard.x = x;
        guard.y = y;
        guard.width = width;
        guard.height = height;
        guard.clone()
    };
    emit_state(app, &snapshot);
    Ok(snapshot)
}

/// Records the user's dragged position when `WindowEvent::Moved` fires for `live-pill`.
pub fn on_window_moved(app: &AppHandle, x: f64, y: f64) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    if let Some(pill) = app.try_state::<LivePill>()
        && let Ok(mut guard) = pill.snapshot.lock()
    {
        guard.x = x;
        guard.y = y;
    }
}

/// Removes native anti-self-click monitors and clears visibility state when the window is destroyed.
pub fn on_window_destroyed(app: &AppHandle) {
    if let Some(pill) = app.try_state::<LivePill>() {
        #[cfg(target_os = "macos")]
        pill.mac_monitor.remove();
        #[cfg(windows)]
        pill.win_monitor.remove();
        if let Ok(mut focus) = pill.keyboard_focus.lock() {
            let _ = focus.leave();
        }
        if let Ok(mut guard) = pill.snapshot.lock() {
            guard.visible = false;
            guard.keyboard_focused = false;
            guard.anti_self_click_installed = false;
        }
    }
}

/// Destroys the `live-pill` window synchronously on the main thread (used on `orbynd` restart,
/// matching `quick_launcher::destroy_overlay_windows`).
pub fn destroy_window(app: &AppHandle) -> Result<(), String> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let result = if let Some(window) = handle.get_webview_window(LIVE_PILL_WINDOW) {
            window
                .destroy()
                .map_err(|error| format!("Cannot close the live pill window: {error}."))
        } else {
            Ok(())
        };
        on_window_destroyed(&handle);
        let _ = sender.send(result);
    })
    .map_err(|error| format!("Cannot close the live pill window: {error}."))?;
    receiver
        .recv()
        .map_err(|_| "Cannot close the live pill window: the main thread stopped.".to_owned())?
}

/// Clean teardown on `RunEvent::Exit`: removes native monitors synchronously on the main thread
/// when possible and destroys the floating pill window.
pub fn shutdown(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let removed_sync = app
        .try_state::<LivePill>()
        .is_some_and(|pill| pill.mac_monitor.remove_if_on_main_thread());
    #[cfg(windows)]
    let removed_sync = {
        if let Some(pill) = app.try_state::<LivePill>() {
            pill.win_monitor.remove();
        }
        false
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let removed_sync = false;

    if removed_sync {
        if let Some(window) = app.get_webview_window(LIVE_PILL_WINDOW) {
            let _ = window.destroy();
        }
        if let Some(pill) = app.try_state::<LivePill>()
            && let Ok(mut guard) = pill.snapshot.lock()
        {
            guard.visible = false;
            guard.anti_self_click_installed = false;
        }
        return;
    }

    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(LIVE_PILL_WINDOW) {
            let _ = window.destroy();
        }
        on_window_destroyed(&handle);
    });
}

use crate::presence::require_product_caller as require_main_caller;

fn require_live_pill_only_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    let url = window.url().map_err(|_| FORBIDDEN)?;
    if crate::desktop_origin::is_live_pill_only_caller(window.label(), &url) {
        Ok(())
    } else {
        Err(FORBIDDEN)
    }
}

fn require_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    let url = window.url().map_err(|_| FORBIDDEN)?;
    if crate::desktop_origin::is_live_pill_caller(window.label(), &url) {
        Ok(())
    } else {
        Err(FORBIDDEN)
    }
}

async fn run_on_main<T: Send + 'static>(
    app: AppHandle,
    task: impl FnOnce(&AppHandle) -> Result<T, &'static str> + Send + 'static,
) -> Result<T, &'static str> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = sender.send(task(&handle));
    })
    .map_err(|_| UNAVAILABLE)?;
    tauri::async_runtime::spawn_blocking(move || receiver.recv().map_err(|_| UNAVAILABLE))
        .await
        .map_err(|_| UNAVAILABLE)??
}

#[tauri::command]
pub async fn live_pill_show(
    app: AppHandle,
    window: WebviewWindow,
    options: Option<LivePillShowOptions>,
) -> Result<LivePillStateSnapshot, &'static str> {
    require_main_caller(&window)?;
    let opts = options.unwrap_or_default();
    run_on_main(app, move |app| show_on_main(app, opts)).await
}

#[tauri::command]
pub async fn live_pill_hide(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<LivePillStateSnapshot, &'static str> {
    require_caller(&window)?;
    run_on_main(app, hide_on_main).await
}

#[tauri::command]
pub async fn live_pill_toggle(
    app: AppHandle,
    window: WebviewWindow,
    options: Option<LivePillShowOptions>,
) -> Result<LivePillStateSnapshot, &'static str> {
    require_main_caller(&window)?;
    let opts = options.unwrap_or_default();
    run_on_main(app, move |app| {
        let currently_visible = app
            .state::<LivePill>()
            .snapshot
            .lock()
            .map(|g| g.visible)
            .unwrap_or(false);
        if currently_visible && opts.mode.is_none() {
            hide_on_main(app)
        } else {
            show_on_main(app, opts)
        }
    })
    .await
}

#[tauri::command]
pub async fn live_pill_set_bounds(
    app: AppHandle,
    window: WebviewWindow,
    bounds: LivePillBoundsInput,
) -> Result<LivePillStateSnapshot, &'static str> {
    require_caller(&window)?;
    run_on_main(app, move |app| set_bounds_on_main(app, bounds)).await
}

#[tauri::command]
pub fn live_pill_state(
    window: WebviewWindow,
    pill: tauri::State<'_, LivePill>,
) -> Result<LivePillStateSnapshot, &'static str> {
    require_caller(&window)?;
    pill.snapshot
        .lock()
        .map(|g| g.clone())
        .map_err(|_| UNAVAILABLE)
}

/// Pushes a typed state snapshot strictly from `"main"` to `"live-pill"`.
#[tauri::command]
pub fn live_pill_sync(
    app: AppHandle,
    window: WebviewWindow,
    payload: LivePillSyncPayload,
) -> Result<(), &'static str> {
    require_main_caller(&window)?;
    app.emit_to(LIVE_PILL_WINDOW, LIVE_PILL_SYNC_EVENT, &payload)
        .map_err(|_| UNAVAILABLE)
}

/// Routes a typed user action strictly from `"live-pill"` to `"main"`.
#[tauri::command]
pub fn live_pill_action(
    app: AppHandle,
    window: WebviewWindow,
    action: LivePillAction,
) -> Result<(), &'static str> {
    require_live_pill_only_caller(&window)?;
    let release = focus_release_for_action(&action);
    if !matches!(action, LivePillAction::ReleaseFocus) {
        app.emit_to("main", LIVE_PILL_ACTION_EVENT, &action)
            .map_err(|_| UNAVAILABLE)?;
    }
    focus::dispatch_action_release(&app, release);
    Ok(())
}

#[cfg(test)]
mod tests;
