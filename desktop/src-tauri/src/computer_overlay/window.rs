//! Transparent, borderless, click-through Tauri overlay window lifecycle.
//!
//! Creates an always-on-top, non-focus-stealing window spanning the active monitor and
//! enforces `set_ignore_cursor_events(true)` so physical pointer and keyboard input always
//! pass through to underlying applications.

use tauri::webview::WebviewWindowBuilder;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow};

use super::types::{DesktopOverlayCommand, OverlayCommandEvent, OverlayMode, OverlayModeEvent};

/// Window label for the transparent desktop drawing overlay.
pub const OVERLAY_WINDOW: &str = "computer-overlay";

/// Tauri event emitted to the overlay webview (and main window) on every overlay command.
pub const OVERLAY_COMMAND_EVENT: &str = "computer:overlay_command";

/// Tauri event emitted when the overlay mode (`guide_only` / `controlled`) changes.
pub const OVERLAY_MODE_EVENT: &str = "computer:overlay_mode";

#[derive(Debug, Clone, Copy)]
struct LogicalMonitorBounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn overlay_target_url() -> WebviewUrl {
    WebviewUrl::App("index.html#/computer-overlay".into())
}

fn primary_monitor_bounds(app: &AppHandle) -> LogicalMonitorBounds {
    app.primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let pos = monitor.position();
            let size = monitor.size();
            LogicalMonitorBounds {
                x: f64::from(pos.x) / scale,
                y: f64::from(pos.y) / scale,
                width: f64::from(size.width) / scale,
                height: f64::from(size.height) / scale,
            }
        })
        .unwrap_or(LogicalMonitorBounds {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        })
}

fn ensure_overlay_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(existing) = app.get_webview_window(OVERLAY_WINDOW) {
        let _ = existing.set_ignore_cursor_events(true);
        return Ok(existing);
    }

    let bounds = primary_monitor_bounds(app);
    let target = overlay_target_url();
    let mut builder = WebviewWindowBuilder::new(app, OVERLAY_WINDOW, target)
        .title("Orbyn Computer Overlay")
        .position(bounds.x, bounds.y)
        .inner_size(bounds.width, bounds.height)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .focusable(false)
        .focused(false)
        .background_color(tauri::window::Color(0, 0, 0, 0))
        .visible(false);

    #[cfg(any(target_os = "macos", windows))]
    {
        builder = builder.transparent(true);
    }

    let window = builder.build()?;
    let _ = window.set_ignore_cursor_events(true);
    Ok(window)
}

fn sync_window_bounds(app: &AppHandle, window: &WebviewWindow) {
    let bounds = primary_monitor_bounds(app);
    let _ = window.set_position(LogicalPosition::new(bounds.x, bounds.y));
    let _ = window.set_size(LogicalSize::new(bounds.width, bounds.height));
}

fn emit_overlay_event(app: &AppHandle, event: &OverlayCommandEvent) {
    let _ = app.emit_to(OVERLAY_WINDOW, OVERLAY_COMMAND_EVENT, event);
    let _ = app.emit_to("main", OVERLAY_COMMAND_EVENT, event);
}

/// Ensures the transparent click-through overlay window is visible (without stealing focus)
/// and emits `OVERLAY_COMMAND_EVENT`.
pub fn show_and_emit(app: &AppHandle, event: OverlayCommandEvent) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Ok(window) = ensure_overlay_window(&handle) {
            sync_window_bounds(&handle, &window);
            let _ = window.set_ignore_cursor_events(true);
            let _ = window.show();
        }
        emit_overlay_event(&handle, &event);
    });
}

/// Emits `DesktopOverlayCommand::Clear` and immediately dismisses/hides the overlay window.
///
/// Serialized on the main thread (matching `show_and_emit`) so a rapid `dispatch` -> `clear`
/// sequence always emits in FIFO order.
pub fn hide_and_emit_clear(app: &AppHandle, mode: OverlayMode) {
    let event = OverlayCommandEvent {
        mode,
        command: DesktopOverlayCommand::Clear,
    };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        emit_overlay_event(&handle, &event);
        if let Some(window) = handle.get_webview_window(OVERLAY_WINDOW) {
            let _ = window.hide();
        }
    });
}

/// Emits `"computer:overlay_mode"` (`{ mode }`) to the overlay webview and main window,
/// serialized on the main thread.
pub fn emit_mode(app: &AppHandle, mode: OverlayMode) {
    let event = OverlayModeEvent { mode };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = handle.emit_to(OVERLAY_WINDOW, OVERLAY_MODE_EVENT, &event);
        let _ = handle.emit_to("main", OVERLAY_MODE_EVENT, &event);
    });
}

/// Destroys the overlay window cleanly on application exit.
pub fn destroy(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(OVERLAY_WINDOW) {
            let _ = window.destroy();
        }
    });
}
