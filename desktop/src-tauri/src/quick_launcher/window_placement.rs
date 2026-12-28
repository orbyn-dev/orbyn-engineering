//! Active-monitor cursor placement and macOS floating-window polish for Quick Launcher.

#[cfg(not(target_os = "macos"))]
use tauri::PhysicalPosition;
use tauri::{AppHandle, LogicalPosition, Rect, WebviewWindow};

use super::{LAUNCHER_HEIGHT, LAUNCHER_WIDTH, MENUBAR_HEIGHT, MENUBAR_WIDTH};

/// Logical-pixel bounding rectangle used for tray/monitor placement calculations.
#[derive(Debug, Clone, Copy)]
pub struct LogicalBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Computes the top-left logical position for the menu-bar popover within a monitor's logical bounds.
pub fn popover_position_in_bounds(
    tray: LogicalBounds,
    monitor: LogicalBounds,
    is_macos: bool,
) -> (f64, f64) {
    let margin = 8.0;
    let min_x = monitor.x + margin;
    let max_x = (monitor.x + monitor.width - MENUBAR_WIDTH - margin).max(min_x);
    let centered_x = tray.x + (tray.width / 2.0) - (MENUBAR_WIDTH / 2.0);
    let x = centered_x.clamp(min_x, max_x);
    let min_y = monitor.y + margin;
    let max_y = (monitor.y + monitor.height - MENUBAR_HEIGHT - margin).max(min_y);
    let y = if is_macos {
        (tray.y + tray.height + 6.0).clamp(min_y, max_y)
    } else if tray.y - monitor.y < monitor.height / 2.0 {
        (tray.y + tray.height + 8.0).clamp(min_y, max_y)
    } else {
        (tray.y - MENUBAR_HEIGHT - 8.0).clamp(min_y, max_y)
    };
    (x, y)
}

/// Computes the top-left logical position for the quick launcher within a monitor's logical bounds.
pub fn launcher_position_in_bounds(monitor: LogicalBounds) -> (f64, f64) {
    let x = monitor.x + ((monitor.width - LAUNCHER_WIDTH) / 2.0).max(16.0);
    let y = monitor.y
        + (monitor.height * 0.16).clamp(48.0, (monitor.height - LAUNCHER_HEIGHT - 24.0).max(48.0));
    (x, y)
}

/// AppKit screen frame (`origin` at bottom-left, Y upward) in logical points.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppKitRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Physical monitor rect `(x, y, width, height, scale_factor)` for Windows/Linux cursor lookup.
#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalMonitor {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale_factor: f64,
}

/// Converts a Tauri `Monitor` into top-left logical bounds with a safe default fallback.
pub(super) fn monitor_logical_bounds(monitor: Option<&tauri::Monitor>) -> LogicalBounds {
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

/// Converts an AppKit bottom-left screen rect into top-left global logical coordinates
/// matching Tauri's `LogicalPosition`, given the primary display height in points.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn appkit_rect_to_logical_bounds(rect: AppKitRect, primary_height: f64) -> LogicalBounds {
    LogicalBounds {
        x: rect.x,
        y: primary_height - (rect.y + rect.height),
        width: rect.width,
        height: rect.height,
    }
}

/// Finds the screen containing `cursor` in AppKit coordinates and converts its frame
/// into top-left `LogicalBounds`. Falls back to the first screen if none match.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn active_screen_bounds_appkit(
    screens: &[AppKitRect],
    cursor: (f64, f64),
    primary_height: f64,
) -> Option<LogicalBounds> {
    let (cx, cy) = cursor;
    let hit = screens
        .iter()
        .copied()
        .find(|s| cx >= s.x && cx < s.x + s.width && cy >= s.y && cy < s.y + s.height)
        .or_else(|| {
            screens.iter().copied().find(|s| {
                (s.x..=s.x + s.width).contains(&cx) && (s.y..=s.y + s.height).contains(&cy)
            })
        })
        .or_else(|| screens.first().copied())?;
    Some(appkit_rect_to_logical_bounds(hit, primary_height))
}

/// Physical rectangle `(x, y, width, height)` in global physical pixels (e.g. tray icon bounds).
#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicalRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Computes the global physical `(x, y)` position for the menu-bar popover on a single monitor
/// using that monitor's own DPI scale factor so mixed-DPI moves never inherit the old monitor's scale.
#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
pub fn popover_position_for_physical_monitor(
    monitor: PhysicalMonitor,
    tray: Option<PhysicalRect>,
    is_macos: bool,
) -> (i32, i32) {
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 {
        monitor.scale_factor
    } else {
        1.0
    };
    let local_bounds = LogicalBounds {
        x: 0.0,
        y: 0.0,
        width: monitor.width / scale,
        height: monitor.height / scale,
    };
    let (local_x, local_y) = if let Some(tray) = tray {
        let local_tray = LogicalBounds {
            x: (tray.x - monitor.x) / scale,
            y: (tray.y - monitor.y) / scale,
            width: tray.width / scale,
            height: tray.height / scale,
        };
        popover_position_in_bounds(local_tray, local_bounds, is_macos)
    } else {
        ((local_bounds.width - MENUBAR_WIDTH - 16.0).max(8.0), 32.0)
    };
    (
        (monitor.x + local_x * scale).round() as i32,
        (monitor.y + local_y * scale).round() as i32,
    )
}

/// Computes the global physical `(x, y)` position for the quick launcher on a single monitor
/// using that monitor's own DPI scale factor so mixed-DPI moves never inherit the old monitor's scale.
#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
pub fn launcher_position_for_physical_monitor(monitor: PhysicalMonitor) -> (i32, i32) {
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 {
        monitor.scale_factor
    } else {
        1.0
    };
    let local_bounds = LogicalBounds {
        x: 0.0,
        y: 0.0,
        width: monitor.width / scale,
        height: monitor.height / scale,
    };
    let (local_x, local_y) = launcher_position_in_bounds(local_bounds);
    (
        (monitor.x + local_x * scale).round() as i32,
        (monitor.y + local_y * scale).round() as i32,
    )
}

/// Finds the monitor containing physical `cursor` `(x, y)` and returns the quick launcher's
/// target top-left position in global physical pixels.
#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
pub fn launcher_position_in_physical_monitors(
    monitors: &[PhysicalMonitor],
    cursor: (f64, f64),
) -> Option<(i32, i32)> {
    let (cx, cy) = cursor;
    let hit = monitors
        .iter()
        .copied()
        .find(|m| cx >= m.x && cx < m.x + m.width && cy >= m.y && cy < m.y + m.height)
        .or_else(|| {
            monitors.iter().copied().find(|m| {
                (m.x..=m.x + m.width).contains(&cx) && (m.y..=m.y + m.height).contains(&cy)
            })
        })?;
    Some(launcher_position_for_physical_monitor(hit))
}

#[cfg(target_os = "macos")]
fn active_monitor_bounds_macos() -> Option<LogicalBounds> {
    use objc2_app_kit::{NSEvent, NSScreen};
    use objc2_foundation::MainThreadMarker;

    let mtm = MainThreadMarker::new()?;
    let mouse = NSEvent::mouseLocation();
    let ns_screens = NSScreen::screens(mtm);
    let primary_height = ns_screens
        .firstObject()
        .or_else(|| NSScreen::mainScreen(mtm))
        .map(|s| s.frame().size.height)
        .filter(|h| h.is_finite() && *h > 0.0)?;
    let rects: Vec<AppKitRect> = ns_screens
        .iter()
        .filter_map(|s| {
            let f = s.frame();
            (f.size.width.is_finite()
                && f.size.height.is_finite()
                && f.size.width > 0.0
                && f.size.height > 0.0)
                .then_some(AppKitRect {
                    x: f.origin.x,
                    y: f.origin.y,
                    width: f.size.width,
                    height: f.size.height,
                })
        })
        .collect();
    active_screen_bounds_appkit(&rects, (mouse.x, mouse.y), primary_height)
}

#[cfg(not(target_os = "macos"))]
fn physical_monitor_of(m: &tauri::Monitor) -> PhysicalMonitor {
    let pos = m.position();
    let size = m.size();
    PhysicalMonitor {
        x: f64::from(pos.x),
        y: f64::from(pos.y),
        width: f64::from(size.width),
        height: f64::from(size.height),
        scale_factor: m.scale_factor(),
    }
}

/// Places the quick launcher centered horizontally in the upper third of the active monitor.
#[cfg(target_os = "macos")]
pub(super) fn position_launcher_window(app: &AppHandle, window: &WebviewWindow) {
    let mon = active_monitor_bounds_macos().unwrap_or_else(|| {
        let primary = app.primary_monitor().ok().flatten();
        monitor_logical_bounds(primary.as_ref())
    });
    let (x, y) = launcher_position_in_bounds(mon);
    let _ = window.set_position(LogicalPosition::new(x, y));
}

/// Places the quick launcher centered horizontally in the upper third of the active monitor
/// using global physical pixels so mixed-DPI moves do not scale by the previous monitor's DPI.
#[cfg(not(target_os = "macos"))]
pub(super) fn position_launcher_window(app: &AppHandle, window: &WebviewWindow) {
    let physical_pos = app
        .cursor_position()
        .ok()
        .and_then(|cursor| {
            let monitors: Vec<PhysicalMonitor> = app
                .available_monitors()
                .ok()?
                .iter()
                .map(physical_monitor_of)
                .collect();
            launcher_position_in_physical_monitors(&monitors, (cursor.x, cursor.y))
        })
        .or_else(|| {
            app.primary_monitor().ok().flatten().map(|primary| {
                launcher_position_for_physical_monitor(physical_monitor_of(&primary))
            })
        });
    if let Some((x, y)) = physical_pos {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    } else {
        let (x, y) = launcher_position_in_bounds(monitor_logical_bounds(None));
        let _ = window.set_position(LogicalPosition::new(x, y));
    }
}

fn monitor_for_rect(app: &AppHandle, rect: Option<&Rect>) -> Option<tauri::Monitor> {
    let monitors = app.available_monitors().ok().unwrap_or_default();
    if let Some(rect) = rect
        && let Some(found) = monitors.into_iter().find(|monitor| {
            let scale = monitor.scale_factor();
            let phys = rect.position.to_physical::<f64>(scale);
            let pos = monitor.position();
            let size = monitor.size();
            phys.x >= f64::from(pos.x)
                && phys.x < f64::from(pos.x) + f64::from(size.width)
                && phys.y >= f64::from(pos.y)
                && phys.y < f64::from(pos.y) + f64::from(size.height)
        })
    {
        return Some(found);
    }
    app.primary_monitor().ok().flatten()
}

#[cfg(target_os = "macos")]
pub(super) fn position_menubar_window(app: &AppHandle, window: &WebviewWindow, rect: Option<Rect>) {
    let monitor = monitor_for_rect(app, rect.as_ref());
    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let mon = monitor_logical_bounds(monitor.as_ref());
    let (x, y) = if let Some(rect) = rect {
        let pos = rect.position.to_logical::<f64>(scale);
        let size = rect.size.to_logical::<f64>(scale);
        let tray = LogicalBounds {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        };
        popover_position_in_bounds(tray, mon, true)
    } else {
        (
            (mon.x + mon.width - MENUBAR_WIDTH - 16.0).max(mon.x + 8.0),
            mon.y + 32.0,
        )
    };
    let _ = window.set_position(LogicalPosition::new(x, y));
}

/// Places the menu-bar popover using global physical pixels on Windows/Linux so mixed-DPI moves
/// never scale by the previous monitor's DPI.
#[cfg(not(target_os = "macos"))]
pub(super) fn position_menubar_window(app: &AppHandle, window: &WebviewWindow, rect: Option<Rect>) {
    if let Some(monitor) = monitor_for_rect(app, rect.as_ref()) {
        let phys_mon = physical_monitor_of(&monitor);
        let tray = rect.map(|r| {
            let pos = r.position.to_physical::<f64>(phys_mon.scale_factor);
            let size = r.size.to_physical::<f64>(phys_mon.scale_factor);
            PhysicalRect {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
            }
        });
        let (x, y) = popover_position_for_physical_monitor(phys_mon, tray, false);
        let _ = window.set_position(PhysicalPosition::new(x, y));
        return;
    }
    let mon = monitor_logical_bounds(None);
    let (x, y) = if let Some(rect) = rect {
        let pos = rect.position.to_logical::<f64>(1.0);
        let size = rect.size.to_logical::<f64>(1.0);
        let tray = LogicalBounds {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        };
        popover_position_in_bounds(tray, mon, false)
    } else {
        (
            (mon.x + mon.width - MENUBAR_WIDTH - 16.0).max(mon.x + 8.0),
            mon.y + 32.0,
        )
    };
    let _ = window.set_position(LogicalPosition::new(x, y));
}

#[cfg(target_os = "macos")]
pub const LAUNCHER_WINDOW_LEVEL: isize = crate::desktop_coord::window_levels::QUICK_LAUNCHER;

#[cfg(target_os = "macos")]
pub fn launcher_collection_behavior() -> objc2_app_kit::NSWindowCollectionBehavior {
    use objc2_app_kit::NSWindowCollectionBehavior;
    NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary
}

/// Applies canonical floating window level, full-screen Space behavior, and screen-capture
/// exclusion (`NSWindowSharingType::None`) to the quick launcher / menu-bar overlay window.
#[cfg(target_os = "macos")]
pub(crate) fn configure_window(window: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowSharingType};

    if let Ok(raw) = window.ns_window()
        && !raw.is_null()
    {
        // SAFETY: `window.ns_window()` returns a valid `NSWindow*` owned by Tauri on the main thread.
        let ns_window: &NSWindow = unsafe { &*(raw as *const NSWindow) };
        ns_window.setLevel(LAUNCHER_WINDOW_LEVEL);
        ns_window.setCollectionBehavior(launcher_collection_behavior());
        ns_window.setSharingType(NSWindowSharingType::None);
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn configure_window(_window: &WebviewWindow) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_screen_appkit_picks_cursor_monitor_and_converts_top_left_origin() {
        let primary = AppKitRect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        // Secondary display to the right whose bottom sits 180pt below primary's bottom (top aligned).
        let right = AppKitRect {
            x: 1440.0,
            y: -180.0,
            width: 1920.0,
            height: 1080.0,
        };
        // Secondary display stacked directly above primary.
        let above = AppKitRect {
            x: 0.0,
            y: 900.0,
            width: 1920.0,
            height: 1080.0,
        };
        let screens = [primary, right, above];

        let on_right = active_screen_bounds_appkit(&screens, (2000.0, 200.0), 900.0).unwrap();
        assert_eq!(
            (on_right.x, on_right.y, on_right.width, on_right.height),
            (1440.0, 0.0, 1920.0, 1080.0)
        );
        let (lx, ly) = launcher_position_in_bounds(on_right);
        assert_eq!(lx, 1440.0 + (1920.0 - 560.0) / 2.0);
        assert_eq!(ly, 1080.0 * 0.16);

        let on_above = active_screen_bounds_appkit(&screens, (500.0, 1400.0), 900.0).unwrap();
        assert_eq!(
            (on_above.x, on_above.y, on_above.width, on_above.height),
            (0.0, -1080.0, 1920.0, 1080.0)
        );

        // Out-of-bounds cursor falls back to the first (primary) screen.
        let fallback = active_screen_bounds_appkit(&screens, (9999.0, 9999.0), 900.0).unwrap();
        assert_eq!(
            (fallback.x, fallback.y, fallback.width, fallback.height),
            (0.0, 0.0, 1440.0, 900.0)
        );
    }

    #[test]
    fn active_monitor_physical_places_launcher_in_global_physical_pixels_across_mixed_dpi() {
        // Primary 2x (0..2880 x 1800) with secondary 1x to its right (2880..4800 x 1080).
        let two_x_then_one_x = [
            PhysicalMonitor {
                x: 0.0,
                y: 0.0,
                width: 2880.0,
                height: 1800.0,
                scale_factor: 2.0,
            },
            PhysicalMonitor {
                x: 2880.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
                scale_factor: 1.0,
            },
        ];
        // Cursor on 1x secondary: local logical offset is ((1920-560)/2 = 680, 1080*0.16 = 172.8),
        // mapped directly to physical (2880 + 680*1, 0 + 172.8*1) = (3560, 173).
        assert_eq!(
            launcher_position_in_physical_monitors(&two_x_then_one_x, (3200.0, 400.0)),
            Some((3560, 173))
        );
        // Cursor on 2x primary: local logical size 1440x900 -> offset (440, 144) -> physical (880, 288).
        assert_eq!(
            launcher_position_in_physical_monitors(&two_x_then_one_x, (400.0, 400.0)),
            Some((880, 288))
        );

        // Primary 1x (0..1920 x 1080) with secondary 2x to its right (1920..4800 x 1800).
        let one_x_then_two_x = [
            PhysicalMonitor {
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
                scale_factor: 1.0,
            },
            PhysicalMonitor {
                x: 1920.0,
                y: 0.0,
                width: 2880.0,
                height: 1800.0,
                scale_factor: 2.0,
            },
        ];
        // Cursor on 2x secondary: local logical size 1440x900 -> offset (440, 144) ->
        // global physical (1920 + 440*2, 0 + 144*2) = (2800, 288).
        assert_eq!(
            launcher_position_in_physical_monitors(&one_x_then_two_x, (2500.0, 400.0)),
            Some((2800, 288))
        );
        assert!(
            launcher_position_in_physical_monitors(&one_x_then_two_x, (-50.0, -50.0)).is_none()
        );
    }

    #[test]
    fn popover_position_physical_places_menubar_in_global_physical_pixels_across_mixed_dpi() {
        // 2x secondary monitor to the right of a 1x primary (1920..4800 x 1800, scale 2.0 -> 1440x900 logical).
        let secondary_2x = PhysicalMonitor {
            x: 1920.0,
            y: 0.0,
            width: 2880.0,
            height: 1800.0,
            scale_factor: 2.0,
        };
        // Bottom-right tray icon on 2x secondary: local logical (1340, 860, 24, 40) ->
        // local popover (1092, 372) -> global physical (1920 + 1092*2, 0 + 372*2) = (4104, 744).
        let tray_bottom_2x = PhysicalRect {
            x: 1920.0 + 1340.0 * 2.0,
            y: 860.0 * 2.0,
            width: 48.0,
            height: 80.0,
        };
        assert_eq!(
            popover_position_for_physical_monitor(secondary_2x, Some(tray_bottom_2x), false),
            (4104, 744)
        );
        // Fallback without tray rect on 2x secondary: local logical (1084, 32) -> physical (4088, 64).
        assert_eq!(
            popover_position_for_physical_monitor(secondary_2x, None, false),
            (4088, 64)
        );

        // 1x secondary monitor to the right of a 2x primary (2880..4800 x 1080, scale 1.0).
        let secondary_1x = PhysicalMonitor {
            x: 2880.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
            scale_factor: 1.0,
        };
        // Top-right taskbar tray icon on 1x secondary: local logical (1700, 0, 24, 40) ->
        // local popover (1542, 48) -> global physical (2880 + 1542, 48) = (4422, 48).
        let tray_top_1x = PhysicalRect {
            x: 2880.0 + 1700.0,
            y: 0.0,
            width: 24.0,
            height: 40.0,
        };
        assert_eq!(
            popover_position_for_physical_monitor(secondary_1x, Some(tray_top_1x), false),
            (4422, 48)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_window_level_and_collection_behavior_match_desktop_coord() {
        use objc2_app_kit::NSWindowCollectionBehavior;
        assert_eq!(
            LAUNCHER_WINDOW_LEVEL,
            crate::desktop_coord::window_levels::QUICK_LAUNCHER
        );
        assert_eq!(LAUNCHER_WINDOW_LEVEL, 3);
        let behavior = launcher_collection_behavior();
        assert!(behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces));
        assert!(behavior.contains(NSWindowCollectionBehavior::FullScreenAuxiliary));
    }
}
