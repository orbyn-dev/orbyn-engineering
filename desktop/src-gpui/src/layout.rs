//! Zero-reload `OrbynWebview` layout state machine for ADE <-> IDE mode.
//!
//! One persistent `webview_id` survives every mode and dock transition:
//! - `IdeMode::Ade`: full content area below the 38px titlebar (`visible: true`).
//! - `IdeMode::Ide` + `IdeDockState::Docked`: Right Side Bar (`Part::AuxiliaryBar`, `visible: true`).
//! - `IdeMode::Ide` + `IdeDockState::Hidden`: parked in memory (`visible: false`, zero reload).

use orbyn_contracts::{IdeDockState, IdeMode};
use serde::{Deserialize, Serialize};

/// Default Right Side Bar (`Part::AuxiliaryBar`) width in logical pixels.
pub const DEFAULT_DOCK_WIDTH_PX: u32 = 380;
/// Minimum allowed dock width in logical pixels.
pub const MIN_DOCK_WIDTH_PX: u32 = 320;
/// Maximum allowed dock width in logical pixels.
pub const MAX_DOCK_WIDTH_PX: u32 = 560;
/// Maximum dock width as a percentage of total window width.
pub const MAX_DOCK_WIDTH_PERCENT: u32 = 45;
/// Shared GPUI / RSCode window titlebar height in logical pixels.
pub const TITLEBAR_HEIGHT_PX: u32 = 38;

/// Outer window dimensions in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
}

/// Native `OrbynWebview` bounds and visibility inside the GPUI window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebviewBounds {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub visible: bool,
}

/// Host-level layout action emitted when a keyboard shortcut toggles mode or dock state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostAction {
    ModeChanged { mode: IdeMode, dock: IdeDockState },
    DockChanged { dock: IdeDockState },
}

/// Zero-reload layout state owning one persistent `OrbynWebview` instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostLayoutState {
    webview_id: u64,
    mode: IdeMode,
    dock: IdeDockState,
    dock_width_px: u32,
    titlebar_height_px: u32,
}

impl HostLayoutState {
    /// Creates a new layout state machine with default dock width (380px) and titlebar height (38px).
    pub const fn new(webview_id: u64, mode: IdeMode, dock: IdeDockState) -> Self {
        Self {
            webview_id,
            mode,
            dock,
            dock_width_px: DEFAULT_DOCK_WIDTH_PX,
            titlebar_height_px: TITLEBAR_HEIGHT_PX,
        }
    }

    /// Persistent `OrbynWebview` handle ID that never changes across mode/dock transitions.
    pub const fn webview_id(&self) -> u64 {
        self.webview_id
    }

    pub const fn mode(&self) -> IdeMode {
        self.mode
    }

    pub const fn dock(&self) -> IdeDockState {
        self.dock
    }

    pub const fn dock_width_px(&self) -> u32 {
        self.dock_width_px
    }

    pub const fn titlebar_height_px(&self) -> u32 {
        self.titlebar_height_px
    }

    /// Updates the preferred dock width, clamped to `320..=560` logical pixels.
    pub fn set_dock_width_px(&mut self, width_px: u32) {
        self.dock_width_px = width_px.clamp(MIN_DOCK_WIDTH_PX, MAX_DOCK_WIDTH_PX);
    }

    /// Transitions surface mode and optional dock state while preserving `webview_id`.
    pub fn set_mode(&mut self, mode: IdeMode, dock: Option<IdeDockState>) {
        self.mode = mode;
        if let Some(next_dock) = dock {
            self.dock = next_dock;
        }
    }

    /// Computes the clamped dock width for a window width (`320..=560` and `<= 45%` of window width).
    pub fn clamped_dock_width(&self, window_width: u32) -> u32 {
        let clamped = self
            .dock_width_px
            .clamp(MIN_DOCK_WIDTH_PX, MAX_DOCK_WIDTH_PX);
        let max_by_ratio = ((u64::from(window_width) * u64::from(MAX_DOCK_WIDTH_PERCENT)) / 100)
            .min(u64::from(u32::MAX)) as u32;
        clamped.min(max_by_ratio)
    }

    /// Computes native `OrbynWebview` geometry for the given `window` size.
    pub fn webview_bounds(&self, window: WindowSize) -> WebviewBounds {
        let content_height = window.height.saturating_sub(self.titlebar_height_px);
        match (self.mode, self.dock) {
            (IdeMode::Ade, _) => WebviewBounds {
                x: 0,
                y: self.titlebar_height_px,
                width: window.width,
                height: content_height,
                visible: true,
            },
            (IdeMode::Ide, IdeDockState::Docked) => {
                let dock_w = self.clamped_dock_width(window.width);
                WebviewBounds {
                    x: window.width.saturating_sub(dock_w),
                    y: self.titlebar_height_px,
                    width: dock_w,
                    height: content_height,
                    visible: true,
                }
            }
            (IdeMode::Ide, IdeDockState::Hidden) => {
                let dock_w = self.clamped_dock_width(window.width);
                WebviewBounds {
                    x: window.width.saturating_sub(dock_w),
                    y: self.titlebar_height_px,
                    width: dock_w,
                    height: content_height,
                    visible: false,
                }
            }
        }
    }

    /// Handles host keyboard shortcuts:
    /// - `"mod+alt+e"` toggles `IdeMode::Ade` <-> `IdeMode::Ide`.
    /// - `"mod+l"` toggles `IdeDockState::Docked` <-> `IdeDockState::Hidden` ONLY when in `IdeMode::Ide`.
    pub fn handle_shortcut(&mut self, chord: &str) -> Option<HostAction> {
        let normalized = chord.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "mod+alt+e" => {
                self.mode = match self.mode {
                    IdeMode::Ade => IdeMode::Ide,
                    IdeMode::Ide => IdeMode::Ade,
                };
                Some(HostAction::ModeChanged {
                    mode: self.mode,
                    dock: self.dock,
                })
            }
            "mod+l" => {
                if self.mode != IdeMode::Ide {
                    return None;
                }
                self.dock = match self.dock {
                    IdeDockState::Docked => IdeDockState::Hidden,
                    IdeDockState::Hidden => IdeDockState::Docked,
                };
                Some(HostAction::DockChanged { dock: self.dock })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webview_id_persists_across_ade_ide_docked_hidden_roundtrip() {
        let mut layout = HostLayoutState::new(99, IdeMode::Ade, IdeDockState::Docked);
        let window = WindowSize {
            width: 1500,
            height: 900,
        };

        assert_eq!(layout.webview_id(), 99);
        let ade_bounds = layout.webview_bounds(window);
        assert_eq!(
            ade_bounds,
            WebviewBounds {
                x: 0,
                y: 38,
                width: 1500,
                height: 862,
                visible: true,
            }
        );

        // ADE -> IDE Docked
        assert_eq!(
            layout.handle_shortcut("mod+alt+e"),
            Some(HostAction::ModeChanged {
                mode: IdeMode::Ide,
                dock: IdeDockState::Docked,
            })
        );
        assert_eq!(layout.webview_id(), 99);
        assert_eq!(
            layout.webview_bounds(window),
            WebviewBounds {
                x: 1120,
                y: 38,
                width: 380,
                height: 862,
                visible: true,
            }
        );

        // IDE Docked -> IDE Hidden
        assert_eq!(
            layout.handle_shortcut("mod+l"),
            Some(HostAction::DockChanged {
                dock: IdeDockState::Hidden,
            })
        );
        assert_eq!(layout.webview_id(), 99);
        let hidden = layout.webview_bounds(window);
        assert!(!hidden.visible);

        // IDE Hidden -> ADE
        assert_eq!(
            layout.handle_shortcut("mod+alt+e"),
            Some(HostAction::ModeChanged {
                mode: IdeMode::Ade,
                dock: IdeDockState::Hidden,
            })
        );
        assert_eq!(layout.webview_id(), 99);
        assert_eq!(layout.webview_bounds(window), ade_bounds);
    }

    #[test]
    fn dock_width_clamps_for_narrow_760px_and_wide_1500px_windows() {
        let mut layout = HostLayoutState::new(1, IdeMode::Ide, IdeDockState::Docked);

        // Narrow 760px window: 45% of 760 is 342px (< default 380px).
        let narrow = layout.webview_bounds(WindowSize {
            width: 760,
            height: 600,
        });
        assert_eq!(
            narrow,
            WebviewBounds {
                x: 418,
                y: 38,
                width: 342,
                height: 562,
                visible: true,
            }
        );

        // Wide 1500px window with oversized preferred width clamps to 560px (<= 45% = 675px).
        layout.set_dock_width_px(900);
        assert_eq!(layout.dock_width_px(), 560);
        let wide = layout.webview_bounds(WindowSize {
            width: 1500,
            height: 900,
        });
        assert_eq!(
            wide,
            WebviewBounds {
                x: 940,
                y: 38,
                width: 560,
                height: 862,
                visible: true,
            }
        );

        // Undersized preferred width clamps up to 320px.
        layout.set_dock_width_px(100);
        assert_eq!(layout.dock_width_px(), 320);
        assert_eq!(layout.clamped_dock_width(1500), 320);
    }

    #[test]
    fn mod_l_is_ignored_in_ade_mode_and_active_in_ide_mode() {
        let mut layout = HostLayoutState::new(7, IdeMode::Ade, IdeDockState::Docked);
        assert_eq!(layout.handle_shortcut("mod+l"), None);
        assert_eq!(layout.dock(), IdeDockState::Docked);

        layout.handle_shortcut("MOD+ALT+E");
        assert_eq!(layout.mode(), IdeMode::Ide);
        assert_eq!(
            layout.handle_shortcut("MOD+L"),
            Some(HostAction::DockChanged {
                dock: IdeDockState::Hidden,
            })
        );
        assert_eq!(layout.handle_shortcut("ctrl+p"), None);
    }

    #[test]
    fn webview_bounds_saturates_cleanly_under_sub_minimum_window_sizes() {
        let small = WindowSize {
            width: 200,
            height: 20,
        };
        let zero = WindowSize {
            width: 0,
            height: 0,
        };

        let ade = HostLayoutState::new(1, IdeMode::Ade, IdeDockState::Docked);
        assert_eq!(
            ade.webview_bounds(small),
            WebviewBounds {
                x: 0,
                y: TITLEBAR_HEIGHT_PX,
                width: 200,
                height: 0,
                visible: true,
            }
        );
        assert_eq!(
            ade.webview_bounds(zero),
            WebviewBounds {
                x: 0,
                y: TITLEBAR_HEIGHT_PX,
                width: 0,
                height: 0,
                visible: true,
            }
        );

        let ide_docked = HostLayoutState::new(2, IdeMode::Ide, IdeDockState::Docked);
        assert_eq!(
            ide_docked.webview_bounds(small),
            WebviewBounds {
                x: 110,
                y: TITLEBAR_HEIGHT_PX,
                width: 90,
                height: 0,
                visible: true,
            }
        );
        assert_eq!(
            ide_docked.webview_bounds(zero),
            WebviewBounds {
                x: 0,
                y: TITLEBAR_HEIGHT_PX,
                width: 0,
                height: 0,
                visible: true,
            }
        );

        let ide_hidden = HostLayoutState::new(3, IdeMode::Ide, IdeDockState::Hidden);
        assert_eq!(
            ide_hidden.webview_bounds(small),
            WebviewBounds {
                x: 110,
                y: TITLEBAR_HEIGHT_PX,
                width: 90,
                height: 0,
                visible: false,
            }
        );
        assert_eq!(
            ide_hidden.webview_bounds(zero),
            WebviewBounds {
                x: 0,
                y: TITLEBAR_HEIGHT_PX,
                width: 0,
                height: 0,
                visible: false,
            }
        );
    }
}
