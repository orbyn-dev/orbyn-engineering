//! Transparent, borderless, click-through Tauri overlay window lifecycle.
//!
//! Creates an always-on-top, non-focus-stealing window spanning the target monitor (matched
//! across all connected displays via `available_monitors()` or explicit display bounds) and
//! enforces `set_ignore_cursor_events(true)` so physical pointer and keyboard input always
//! pass through to underlying applications.
//!
//! On macOS, uses a non-activating `NSPanel` at `COMPUTER_OVERLAY` (`10`) with `CanJoinAllSpaces |
//! FullScreenAuxiliary | IgnoresCycle`, `NSWindowSharingType::None`, and `ignoresMouseEvents`.
//! On Windows/Linux, places the window in physical virtual-desktop bounds (`PhysicalPosition`/`Size`).

use tauri::webview::WebviewWindowBuilder;
use tauri::{AppHandle, Emitter, Manager, Monitor, WebviewUrl, WebviewWindow};
#[cfg(any(test, not(target_os = "macos")))]
use tauri::{PhysicalPosition, PhysicalSize};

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

fn sanitize_scale(s: f64) -> f64 {
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

/// Converts raw monitor position/size into logical (macOS) or physical (`scale = 1.0`) bounds.
pub fn logical_monitor_bounds(x: i32, y: i32, w: u32, h: u32, scale: f64) -> OverlayDisplayBounds {
    let s = sanitize_scale(scale);
    OverlayDisplayBounds {
        x: f64::from(x) / s,
        y: f64::from(y) / s,
        width: f64::from(w) / s,
        height: f64::from(h) / s,
    }
}

#[cfg(any(test, not(target_os = "macos")))]
pub fn physical_monitor_bounds(x: i32, y: i32, w: u32, h: u32) -> OverlayDisplayBounds {
    logical_monitor_bounds(x, y, w, h, 1.0)
}

#[cfg(any(test, not(target_os = "macos")))]
pub fn bounds_to_physical(b: OverlayDisplayBounds) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let i = |v: f64| v.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
    let u = |v: f64| v.round().clamp(1.0, f64::from(u32::MAX)) as u32;
    (
        PhysicalPosition::new(i(b.x), i(b.y)),
        PhysicalSize::new(u(b.width), u(b.height)),
    )
}

pub fn localize_command_for_display(
    cmd: &DesktopOverlayCommand,
    b: OverlayDisplayBounds,
    scale: f64,
) -> DesktopOverlayCommand {
    cmd.translate(-b.x, -b.y).scale(1.0 / sanitize_scale(scale))
}

fn monitor_bounds_and_scale(m: &Monitor) -> (OverlayDisplayBounds, f64) {
    let (s, p, sz) = (sanitize_scale(m.scale_factor()), m.position(), m.size());
    #[cfg(target_os = "macos")]
    {
        (
            logical_monitor_bounds(p.x, p.y, sz.width, sz.height, s),
            1.0,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        (physical_monitor_bounds(p.x, p.y, sz.width, sz.height), s)
    }
}

/// Resolves which monitor should host the overlay for `command`.
///
/// Precedence:
/// 1. Explicit valid `display` bounds when provided by caller.
/// 2. Any monitor in `monitors` whose bounds contain `command.anchor_point()`.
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

fn ensure_overlay_window(
    app: &AppHandle,
    initial_bounds: OverlayDisplayBounds,
) -> tauri::Result<WebviewWindow> {
    let _ = initial_bounds;
    if let Some(existing) = app.get_webview_window(OVERLAY_WINDOW) {
        let _ = existing.set_ignore_cursor_events(true);
        return Ok(existing);
    }

    let target = overlay_target_url();
    #[cfg(target_os = "macos")]
    let init = initial_bounds;
    #[cfg(not(target_os = "macos"))]
    let init = OverlayDisplayBounds {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
    let mut builder = WebviewWindowBuilder::new(app, OVERLAY_WINDOW, target)
        .title("Orbyn Computer Overlay")
        .position(init.x, init.y)
        .inner_size(init.width, init.height)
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

pub fn resolve_target_monitor_with_scale_for_app(
    app: &AppHandle,
    command: &DesktopOverlayCommand,
    explicit: Option<OverlayDisplayBounds>,
) -> (OverlayDisplayBounds, f64) {
    let (primary, primary_scale) = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| monitor_bounds_and_scale(&m))
        .unwrap_or((FALLBACK_MONITOR, 1.0));
    let entries: Vec<_> = app
        .available_monitors()
        .ok()
        .map(|l| l.iter().map(monitor_bounds_and_scale).collect())
        .unwrap_or_default();
    let monitors: Vec<_> = entries.iter().map(|(b, _)| *b).collect();
    let chosen = select_target_monitor(command, explicit, &monitors, primary);
    let scale = entries
        .iter()
        .find_map(|(b, s)| (*b == chosen).then_some(*s))
        .unwrap_or(primary_scale);
    (chosen, scale)
}

#[cfg(not(target_os = "macos"))]
fn sync_and_show_non_macos(window: &WebviewWindow, bounds: OverlayDisplayBounds) {
    let (pos, size) = bounds_to_physical(bounds);
    // Position first so Windows Per-Monitor DPI v2 switches to the target monitor's DPI before
    // applying the physical size, then re-apply position to eliminate cross-DPI origin drift.
    let _ = window.set_position(pos);
    let _ = window.set_size(size);
    let _ = window.set_position(pos);
    let _ = window.set_ignore_cursor_events(true);
    let _ = window.show();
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
        let (bounds, scale) =
            resolve_target_monitor_with_scale_for_app(&handle, &event.command, event.display);

        if let Ok(window) = ensure_overlay_window(&handle, bounds) {
            #[cfg(target_os = "macos")]
            super::macos::show_overlay_panel(&window, bounds);

            #[cfg(not(target_os = "macos"))]
            sync_and_show_non_macos(&window, bounds);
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
            command: localize_command_for_display(&event.command, bounds, scale),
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
            #[cfg(target_os = "macos")]
            super::macos::hide_overlay_panel(&window);

            #[cfg(not(target_os = "macos"))]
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
            #[cfg(target_os = "macos")]
            super::macos::destroy_overlay_panel(&window);

            #[cfg(not(target_os = "macos"))]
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

    #[test]
    fn mixed_dpi_virtual_desktop_physical_bounds_remain_contiguous_and_scale_to_css() {
        let p4k = physical_monitor_bounds(0, 0, 3840, 2160);
        let r1080 = physical_monitor_bounds(3840, 0, 1920, 1080);
        let l1080 = physical_monitor_bounds(-1920, -240, 1920, 1080);
        let cmd = DesktopOverlayCommand::PreClickRipple {
            x: 2400.0,
            y: 1080.0,
        };
        let chosen = select_target_monitor(&cmd, None, &[p4k, r1080, l1080], p4k);
        assert_eq!(chosen, p4k);
        let css = localize_command_for_display(&cmd, chosen, 2.0);
        assert_eq!(
            css,
            DesktopOverlayCommand::PreClickRipple {
                x: 1200.0,
                y: 540.0
            }
        );
        assert_eq!(
            bounds_to_physical(l1080),
            (
                PhysicalPosition::new(-1920, -240),
                PhysicalSize::new(1920, 1080)
            )
        );
        let mac = logical_monitor_bounds(2880, 0, 5120, 2880, 2.0);
        assert_eq!(
            (mac.x, mac.y, mac.width, mac.height),
            (1440.0, 0.0, 2560.0, 1440.0)
        );
    }
}
