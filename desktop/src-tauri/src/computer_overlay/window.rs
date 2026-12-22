//! Transparent, borderless, click-through Tauri overlay window lifecycle.
//!
//! Creates an always-on-top, non-focus-stealing window spanning the target monitor (matched
//! across all connected displays via `available_monitors()` or explicit display bounds) and
//! enforces `set_ignore_cursor_events(true)` so physical pointer and keyboard input always
//! pass through to underlying applications.
//!
//! On macOS, configures `NSWindowCollectionBehaviorCanJoinAllSpaces | FullScreenAuxiliary |
//! IgnoresCycle` and `NSWindowSharingNone` so the overlay spans full-screen Spaces and never
//! appears in ScreenCaptureKit captures.

use tauri::webview::WebviewWindowBuilder;
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Monitor, WebviewUrl, WebviewWindow,
};

use super::types::{
    DesktopOverlayCommand, OverlayCommandEvent, OverlayDisplayBounds, OverlayMode, OverlayModeEvent,
};

/// Window label for the transparent desktop drawing overlay.
pub const OVERLAY_WINDOW: &str = "computer-overlay";

/// Tauri event emitted to the overlay webview (and main window) on every overlay command.
pub const OVERLAY_COMMAND_EVENT: &str = "computer:overlay_command";

/// Tauri event emitted when the overlay mode (`guide_only` / `controlled`) changes.
pub const OVERLAY_MODE_EVENT: &str = "computer:overlay_mode";

const FALLBACK_MONITOR: OverlayDisplayBounds = OverlayDisplayBounds {
    x: 0.0,
    y: 0.0,
    width: 1440.0,
    height: 900.0,
};

fn overlay_target_url() -> WebviewUrl {
    WebviewUrl::App("index.html#/computer-overlay".into())
}

fn monitor_to_logical_bounds(monitor: &Monitor) -> OverlayDisplayBounds {
    let scale = monitor.scale_factor();
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let pos = monitor.position();
    let size = monitor.size();
    OverlayDisplayBounds {
        x: f64::from(pos.x) / scale,
        y: f64::from(pos.y) / scale,
        width: f64::from(size.width) / scale,
        height: f64::from(size.height) / scale,
    }
}

fn primary_monitor_bounds(app: &AppHandle) -> OverlayDisplayBounds {
    app.primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| monitor_to_logical_bounds(&monitor))
        .unwrap_or(FALLBACK_MONITOR)
}

fn available_monitor_bounds(app: &AppHandle) -> Vec<OverlayDisplayBounds> {
    app.available_monitors()
        .ok()
        .map(|list| list.iter().map(monitor_to_logical_bounds).collect())
        .unwrap_or_default()
}

/// Resolves which monitor should host the overlay for `command`.
///
/// Precedence:
/// 1. Explicit valid `display` bounds when provided by caller.
/// 2. Any monitor in `monitors` whose logical bounds contain `command.anchor_point()`.
/// 3. Nearest monitor in `monitors` when the point lies slightly outside all monitors.
/// 4. `primary` fallback.
pub fn select_target_monitor(
    command: &DesktopOverlayCommand,
    explicit: Option<OverlayDisplayBounds>,
    monitors: &[OverlayDisplayBounds],
    primary: OverlayDisplayBounds,
) -> OverlayDisplayBounds {
    if let Some(bounds) = explicit
        && bounds.is_valid()
    {
        return bounds;
    }
    let Some(anchor) = command.anchor_point() else {
        return primary;
    };
    if let Some(matched) = monitors.iter().find(|m| m.is_valid() && m.contains(anchor)) {
        return *matched;
    }
    monitors
        .iter()
        .filter(|m| m.is_valid())
        .min_by(|a, b| {
            let da = distance_sq_to_monitor(anchor.x, anchor.y, **a);
            let db = distance_sq_to_monitor(anchor.x, anchor.y, **b);
            da.total_cmp(&db)
        })
        .copied()
        .unwrap_or(primary)
}

fn distance_sq_to_monitor(px: f64, py: f64, m: OverlayDisplayBounds) -> f64 {
    let clamped_x = px.clamp(m.x, m.x + m.width);
    let clamped_y = py.clamp(m.y, m.y + m.height);
    let dx = px - clamped_x;
    let dy = py - clamped_y;
    dx * dx + dy * dy
}

#[cfg(target_os = "macos")]
fn configure_macos_overlay_window(window: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior, NSWindowSharingType};

    let Ok(raw) = window.ns_window() else {
        return;
    };
    let ptr = raw.cast::<NSWindow>();
    if ptr.is_null() {
        return;
    }
    // SAFETY: `ns_window()` returns the AppKit `NSWindow` owned by this Tauri window,
    // and this helper is invoked strictly inside `app.run_on_main_thread`.
    let ns_window = unsafe { &*ptr };
    ns_window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    ns_window.setSharingType(NSWindowSharingType::None);
}

#[cfg(not(target_os = "macos"))]
fn configure_macos_overlay_window(_window: &WebviewWindow) {}

fn ensure_overlay_window(
    app: &AppHandle,
    initial_bounds: OverlayDisplayBounds,
) -> tauri::Result<WebviewWindow> {
    if let Some(existing) = app.get_webview_window(OVERLAY_WINDOW) {
        let _ = existing.set_ignore_cursor_events(true);
        configure_macos_overlay_window(&existing);
        return Ok(existing);
    }

    let target = overlay_target_url();
    let mut builder = WebviewWindowBuilder::new(app, OVERLAY_WINDOW, target)
        .title("Orbyn Computer Overlay")
        .position(initial_bounds.x, initial_bounds.y)
        .inner_size(initial_bounds.width, initial_bounds.height)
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
    configure_macos_overlay_window(&window);
    Ok(window)
}

/// Resolves the target monitor bounds from Tauri's live display list (or explicit override).
pub fn resolve_target_monitor_for_app(
    app: &AppHandle,
    command: &DesktopOverlayCommand,
    explicit: Option<OverlayDisplayBounds>,
) -> OverlayDisplayBounds {
    let primary = primary_monitor_bounds(app);
    let monitors = available_monitor_bounds(app);
    select_target_monitor(command, explicit, &monitors, primary)
}

fn sync_window_bounds(window: &WebviewWindow, bounds: OverlayDisplayBounds) {
    // Set size BEFORE position so macOS/tao's `setFrameTopLeftPoint` computes AppKit's
    // bottom-left frame origin using the target monitor's height, not the previous height.
    let _ = window.set_size(LogicalSize::new(bounds.width, bounds.height));
    let _ = window.set_position(LogicalPosition::new(bounds.x, bounds.y));
}

fn emit_overlay_event(app: &AppHandle, event: &OverlayCommandEvent) {
    let _ = app.emit_to(OVERLAY_WINDOW, OVERLAY_COMMAND_EVENT, event);
    let _ = app.emit_to("main", OVERLAY_COMMAND_EVENT, event);
}

/// Ensures the transparent click-through overlay window spans the target display
/// (without stealing focus) and emits `OVERLAY_COMMAND_EVENT` with monitor-local coordinates.
pub fn show_and_emit(app: &AppHandle, event: OverlayCommandEvent, switched_monitor: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let bounds = resolve_target_monitor_for_app(&handle, &event.command, event.display);

        if let Ok(window) = ensure_overlay_window(&handle, bounds) {
            sync_window_bounds(&window, bounds);
            configure_macos_overlay_window(&window);
            let _ = window.set_ignore_cursor_events(true);
            let _ = window.show();
        }

        if switched_monitor {
            emit_overlay_event(
                &handle,
                &OverlayCommandEvent {
                    mode: event.mode,
                    command: DesktopOverlayCommand::Clear,
                    display: Some(bounds),
                },
            );
        }

        let localized = OverlayCommandEvent {
            mode: event.mode,
            command: event.command.translate(-bounds.x, -bounds.y),
            display: Some(bounds),
        };
        emit_overlay_event(&handle, &localized);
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
        display: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer_overlay::types::{OverlayPoint, OverlayRect};

    fn multi_monitors() -> (OverlayDisplayBounds, Vec<OverlayDisplayBounds>) {
        let primary = OverlayDisplayBounds {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        let right = OverlayDisplayBounds {
            x: 1440.0,
            y: 0.0,
            width: 2560.0,
            height: 1440.0,
        };
        let left = OverlayDisplayBounds {
            x: -1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        (primary, vec![primary, right, left])
    }

    #[test]
    fn selects_secondary_and_negative_origin_monitors_by_command_coordinates() {
        let (primary, monitors) = multi_monitors();

        let on_right = DesktopOverlayCommand::PreClickRipple {
            x: 2000.0,
            y: 500.0,
        };
        let selected_right = select_target_monitor(&on_right, None, &monitors, primary);
        assert_eq!(selected_right, monitors[1]);
        assert_eq!(
            on_right.translate(-selected_right.x, -selected_right.y),
            DesktopOverlayCommand::PreClickRipple { x: 560.0, y: 500.0 }
        );

        let on_left = DesktopOverlayCommand::Circle {
            x: -400.0,
            y: 300.0,
            radius: 32.0,
            label: Some("Left display".into()),
        };
        let selected_left = select_target_monitor(&on_left, None, &monitors, primary);
        assert_eq!(selected_left, monitors[2]);
        assert_eq!(
            on_left.translate(-selected_left.x, -selected_left.y),
            DesktopOverlayCommand::Circle {
                x: 1520.0,
                y: 300.0,
                radius: 32.0,
                label: Some("Left display".into()),
            }
        );
    }

    #[test]
    fn explicit_display_override_wins_and_clear_falls_back_to_primary() {
        let (primary, monitors) = multi_monitors();
        let explicit = OverlayDisplayBounds {
            x: 1440.0,
            y: 0.0,
            width: 2560.0,
            height: 1440.0,
        };
        let mark = DesktopOverlayCommand::Mark {
            rect: OverlayRect {
                x: 100.0,
                y: 100.0,
                width: 80.0,
                height: 30.0,
            },
            label: None,
        };
        assert_eq!(
            select_target_monitor(&mark, Some(explicit), &monitors, primary),
            explicit
        );
        assert_eq!(
            select_target_monitor(&DesktopOverlayCommand::Clear, None, &monitors, primary),
            primary
        );

        let arrow = DesktopOverlayCommand::Arrow {
            from: OverlayPoint { x: 100.0, y: 100.0 },
            to: OverlayPoint {
                x: 1600.0,
                y: 400.0,
            },
            label: None,
        };
        assert_eq!(
            select_target_monitor(&arrow, None, &monitors, primary),
            monitors[1]
        );
    }
}
