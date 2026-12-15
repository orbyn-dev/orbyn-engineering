//! The Chat webview retains its identity while Code owns the native window.
//! Older peers can still send a dock field. Code never exposes that view.

use orbyn_contracts::{IdeDockState, IdeMode};
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostAction {
    ModeChanged { mode: IdeMode, dock: IdeDockState },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostLayoutState {
    webview_id: u64,
    mode: IdeMode,
    chat_dock: IdeDockState,
}

impl HostLayoutState {
    pub const fn new(webview_id: u64, mode: IdeMode, dock: IdeDockState) -> Self {
        Self {
            webview_id,
            mode,
            chat_dock: dock,
        }
    }

    pub const fn webview_id(&self) -> u64 {
        self.webview_id
    }

    pub const fn mode(&self) -> IdeMode {
        self.mode
    }

    pub const fn dock(&self) -> IdeDockState {
        match self.mode {
            IdeMode::Ade => self.chat_dock,
            IdeMode::Ide => IdeDockState::Hidden,
        }
    }

    pub fn set_mode(&mut self, mode: IdeMode, dock: Option<IdeDockState>) {
        self.mode = mode;
        if mode == IdeMode::Ade
            && let Some(value) = dock
        {
            self.chat_dock = value;
        }
    }

    pub fn webview_bounds(&self, window: WindowSize) -> WebviewBounds {
        let visible = self.mode == IdeMode::Ade;
        WebviewBounds {
            x: 0,
            y: TITLEBAR_HEIGHT_PX,
            width: if visible { window.width } else { 0 },
            height: if visible {
                window.height.saturating_sub(TITLEBAR_HEIGHT_PX)
            } else {
                0
            },
            visible,
        }
    }

    pub fn handle_shortcut(&mut self, chord: &str) -> Option<HostAction> {
        if !chord.trim().eq_ignore_ascii_case("mod+alt+e") {
            return None;
        }
        self.mode = match self.mode {
            IdeMode::Ade => IdeMode::Ide,
            IdeMode::Ide => IdeMode::Ade,
        };
        Some(HostAction::ModeChanged {
            mode: self.mode,
            dock: self.dock(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_dock_requests_never_expose_chat_in_code() {
        for width in [0, 390, 760, 1500] {
            let window = WindowSize { width, height: 900 };
            let mut layout = HostLayoutState::new(7, IdeMode::Ade, IdeDockState::Docked);
            let chat = layout.webview_bounds(window);
            assert!(chat.visible);
            assert_eq!((chat.width, chat.height), (width, 862));
            assert_eq!(
                layout.handle_shortcut("mod+alt+e"),
                Some(HostAction::ModeChanged {
                    mode: IdeMode::Ide,
                    dock: IdeDockState::Hidden,
                })
            );
            for dock in [IdeDockState::Docked, IdeDockState::Hidden] {
                layout.set_mode(IdeMode::Ide, Some(dock));
                assert_eq!(layout.handle_shortcut("mod+l"), None);
                let hidden = layout.webview_bounds(window);
                assert!(!hidden.visible);
                assert_eq!((hidden.width, hidden.height), (0, 0));
            }
            layout.handle_shortcut("mod+alt+e");
            assert_eq!(layout.webview_bounds(window), chat);
            assert_eq!(layout.webview_id(), 7);
        }
    }

    #[test]
    fn short_windows_saturate() {
        let layout = HostLayoutState::new(1, IdeMode::Ade, IdeDockState::Hidden);
        assert_eq!(
            layout
                .webview_bounds(WindowSize {
                    width: 1,
                    height: 5
                })
                .height,
            0
        );
    }
}
