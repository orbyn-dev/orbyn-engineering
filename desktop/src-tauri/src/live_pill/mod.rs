//! Always-on-top non-activating floating pill (`live-pill`) lifecycle, bounds, and IPC commands.
//!
//! Creates a borderless, transparent, non-activating floating window at
//! `WebviewUrl::App("index.html#/live-pill")` that stays visible across spaces without stealing
//! focus, is excluded from `window-state.json` and screen capture, and tears down cleanly on
//! `orbynd` restart and `RunEvent::Exit`.

#[cfg(target_os = "macos")]
pub mod macos;
pub mod windows;

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::webview::WebviewWindowBuilder;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow};

/// Window label for the always-on-top floating pill.
pub const LIVE_PILL_WINDOW: &str = "live-pill";

/// Tauri event emitted whenever `live-pill` visibility, mode, or bounds change.
pub const LIVE_PILL_STATE_EVENT: &str = "live-pill://state";

const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";

const MIN_WIDTH: f64 = 180.0;
const MAX_WIDTH: f64 = 640.0;
const MIN_HEIGHT: f64 = 44.0;
const MAX_HEIGHT: f64 = 360.0;
const TOP_MARGIN_PX: f64 = 44.0;
const EDGE_MARGIN_PX: f64 = 12.0;

/// Compact vs expanded visual modes of the floating pill.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LivePillMode {
    #[default]
    Ready,
    Voice,
    Approval,
}

/// Optional payload accepted by `live_pill_show` and `live_pill_toggle`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LivePillShowOptions {
    pub mode: Option<LivePillMode>,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

/// Bounds update accepted by `live_pill_set_bounds`.
#[derive(Debug, Clone, Deserialize)]
pub struct LivePillBoundsInput {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: f64,
    pub height: f64,
}

/// Serializable state snapshot returned by `live_pill_*` commands and emitted on `live-pill://state`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LivePillStateSnapshot {
    pub visible: bool,
    pub mode: LivePillMode,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub non_activating: bool,
    pub screen_capture_excluded: bool,
    pub anti_self_click_installed: bool,
}

impl Default for LivePillStateSnapshot {
    fn default() -> Self {
        let (width, height) = preset_size_for_mode(LivePillMode::Ready);
        Self {
            visible: false,
            mode: LivePillMode::Ready,
            x: 0.0,
            y: TOP_MARGIN_PX,
            width,
            height,
            non_activating: false,
            screen_capture_excluded: false,
            anti_self_click_installed: false,
        }
    }
}

/// Logical monitor rectangle used for top-center placement and resize clamping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Managed Tauri state for the floating `live-pill` window.
#[derive(Default)]
pub struct LivePill {
    snapshot: Mutex<LivePillStateSnapshot>,
    #[cfg(target_os = "macos")]
    mac_monitor: macos::MacLivePillMonitor,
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

fn emit_state(app: &AppHandle, snapshot: &LivePillStateSnapshot) {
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
        let _ = app;
        if let Ok(status) = windows::native::configure_window(window) {
            snapshot.non_activating = status.non_activating;
            snapshot.screen_capture_excluded = status.screen_capture_excluded;
            snapshot.anti_self_click_installed = false;
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (app, window, snapshot);
    }
}

fn show_window_no_activate(window: &WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        macos::show_no_activate(window);
    }
    #[cfg(windows)]
    {
        windows::native::show_no_activate(window);
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = window.show();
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
    let monitor = active_monitor_bounds(app);
    let (mode, width, height, x, y) = {
        let guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        let next_mode = options.mode.unwrap_or(guard.mode);
        let (default_w, default_h) = preset_size_for_mode(next_mode);
        let (w, h) = clamp_pill_size(
            options.width.unwrap_or(default_w),
            options.height.unwrap_or(default_h),
        );
        let has_window = app.get_webview_window(LIVE_PILL_WINDOW).is_some();
        let (nx, ny) = if has_window && guard.visible {
            (
                recenter_horizontal_for_resize(guard.x, guard.width, w, monitor),
                guard.y.clamp(
                    monitor.y + EDGE_MARGIN_PX,
                    (monitor.y + monitor.height - h - EDGE_MARGIN_PX)
                        .max(monitor.y + EDGE_MARGIN_PX),
                ),
            )
        } else {
            top_center_position_in_bounds(monitor, w, h)
        };
        (next_mode, w, h, nx, ny)
    };

    let window = ensure_window(app, width, height, x, y).map_err(|_| UNAVAILABLE)?;
    let _ = window.set_size(LogicalSize::new(width, height));
    let _ = window.set_position(LogicalPosition::new(x, y));

    let snapshot = {
        let mut guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        apply_platform_window_config(app, &window, &mut guard);
        guard.visible = true;
        guard.mode = mode;
        guard.x = x;
        guard.y = y;
        guard.width = width;
        guard.height = height;
        guard.clone()
    };

    show_window_no_activate(&window);
    emit_state(app, &snapshot);
    Ok(snapshot)
}

fn hide_on_main(app: &AppHandle) -> Result<LivePillStateSnapshot, &'static str> {
    if let Some(window) = app.get_webview_window(LIVE_PILL_WINDOW) {
        let _ = window.hide();
    }
    let snapshot = {
        let pill = app.state::<LivePill>();
        let mut guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        guard.visible = false;
        guard.clone()
    };
    emit_state(app, &snapshot);
    Ok(snapshot)
}

fn set_bounds_on_main(
    app: &AppHandle,
    bounds: LivePillBoundsInput,
) -> Result<LivePillStateSnapshot, &'static str> {
    let monitor = active_monitor_bounds(app);
    let (width, height) = clamp_pill_size(bounds.width, bounds.height);
    let pill = app.state::<LivePill>();
    let (x, y) = {
        let guard = pill.snapshot.lock().map_err(|_| UNAVAILABLE)?;
        let min_x = monitor.x + EDGE_MARGIN_PX;
        let max_x = (monitor.x + monitor.width - width - EDGE_MARGIN_PX).max(min_x);
        let min_y = monitor.y + EDGE_MARGIN_PX;
        let max_y = (monitor.y + monitor.height - height - EDGE_MARGIN_PX).max(min_y);
        let nx = match bounds.x {
            Some(v) if v.is_finite() => v.clamp(min_x, max_x),
            _ => recenter_horizontal_for_resize(guard.x, guard.width, width, monitor),
        };
        let ny = match bounds.y {
            Some(v) if v.is_finite() => v.clamp(min_y, max_y),
            _ => guard.y.clamp(min_y, max_y),
        };
        (nx, ny)
    };

    if let Some(window) = app.get_webview_window(LIVE_PILL_WINDOW) {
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

/// Removes the macOS anti-self-click monitor and clears visibility state when the window is destroyed.
pub fn on_window_destroyed(app: &AppHandle) {
    if let Some(pill) = app.try_state::<LivePill>() {
        #[cfg(target_os = "macos")]
        pill.mac_monitor.remove();
        if let Ok(mut guard) = pill.snapshot.lock() {
            guard.visible = false;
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

/// Clean teardown on `RunEvent::Exit`: removes native monitors and destroys the floating pill.
pub fn shutdown(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(LIVE_PILL_WINDOW) {
            let _ = window.destroy();
        }
        on_window_destroyed(&handle);
    });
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
    require_caller(&window)?;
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
    require_caller(&window)?;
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

#[cfg(test)]
mod tests;
