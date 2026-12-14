//! System tray / menu bar status icon and popover controller abstractions.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::PlatformError;

/// Visual state badge for the OS system tray / menu bar icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TrayStatus {
    #[default]
    Idle,
    Working,
    NeedsAttention,
    Disconnected,
}

/// Trait abstracting OS menu-bar / system-tray integration.
pub trait TrayBridge: Send + Sync {
    /// Updates the tray icon badge state.
    fn set_status(&self, status: TrayStatus) -> Result<(), String>;
    /// Updates the tray hover tooltip text.
    fn set_tooltip(&self, tooltip: &str) -> Result<(), String>;
}

/// No-op tray bridge used in headless tests or before OS tray wiring is attached.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopTrayBridge;

impl TrayBridge for NoopTrayBridge {
    fn set_status(&self, _status: TrayStatus) -> Result<(), String> {
        Ok(())
    }

    fn set_tooltip(&self, _tooltip: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Screen-space rectangle anchoring a tray popover relative to the OS tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrayPopoverAnchor {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Lifecycle state of the tray popover surface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum TrayPopoverState {
    #[default]
    Closed,
    Open {
        anchor: Option<TrayPopoverAnchor>,
    },
}

/// Context-menu entry attached to the OS tray icon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayMenuItem {
    pub id: String,
    pub label: String,
    pub enabled: bool,
}

/// Extended system-tray controller supporting popover visibility and context menus.
pub trait TrayController: TrayBridge + Send + Sync {
    /// Opens the tray popover, optionally anchored to a screen-space rectangle.
    fn show_popover(
        &self,
        anchor: Option<TrayPopoverAnchor>,
    ) -> Result<TrayPopoverState, PlatformError>;
    /// Closes the tray popover if currently open.
    fn hide_popover(&self) -> Result<TrayPopoverState, PlatformError>;
    /// Toggles the tray popover between open and closed states.
    fn toggle_popover(&self) -> Result<TrayPopoverState, PlatformError>;
    /// Returns the current popover visibility state.
    fn popover_state(&self) -> TrayPopoverState;
    /// Replaces the tray context menu items.
    fn set_menu_items(&self, items: &[TrayMenuItem]) -> Result<(), PlatformError>;
    /// Returns `true` when the tray icon is actively attached to the OS shell.
    fn is_attached(&self) -> bool;
}

#[derive(Debug, Default)]
struct NoopTrayState {
    popover: TrayPopoverState,
    last_anchor: Option<TrayPopoverAnchor>,
    status: TrayStatus,
    tooltip: String,
    menu_items: Vec<TrayMenuItem>,
}

/// Stateful in-memory [`TrayController`] for headless tests and fallback platforms.
#[derive(Debug, Default)]
pub struct NoopTrayController {
    state: Mutex<NoopTrayState>,
}

impl NoopTrayController {
    /// Creates a new detached no-op tray controller in the [`TrayPopoverState::Closed`] state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the most recently set tray status.
    pub fn status(&self) -> TrayStatus {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status
    }

    /// Returns the most recently set tooltip string.
    pub fn tooltip(&self) -> String {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .tooltip
            .clone()
    }

    /// Returns a snapshot of the configured tray menu items.
    pub fn menu_items(&self) -> Vec<TrayMenuItem> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .menu_items
            .clone()
    }
}

impl TrayBridge for NoopTrayController {
    fn set_status(&self, status: TrayStatus) -> Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.status = status;
        Ok(())
    }

    fn set_tooltip(&self, tooltip: &str) -> Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.tooltip = tooltip.to_owned();
        Ok(())
    }
}

impl TrayController for NoopTrayController {
    fn show_popover(
        &self,
        anchor: Option<TrayPopoverAnchor>,
    ) -> Result<TrayPopoverState, PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(a) = anchor {
            guard.last_anchor = Some(a);
        }
        let next = TrayPopoverState::Open {
            anchor: anchor.or(guard.last_anchor),
        };
        guard.popover = next;
        Ok(next)
    }

    fn hide_popover(&self) -> Result<TrayPopoverState, PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.popover = TrayPopoverState::Closed;
        Ok(TrayPopoverState::Closed)
    }

    fn toggle_popover(&self) -> Result<TrayPopoverState, PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let next = match guard.popover {
            TrayPopoverState::Closed => TrayPopoverState::Open {
                anchor: guard.last_anchor,
            },
            TrayPopoverState::Open { .. } => TrayPopoverState::Closed,
        };
        guard.popover = next;
        Ok(next)
    }

    fn popover_state(&self) -> TrayPopoverState {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .popover
    }

    fn set_menu_items(&self, items: &[TrayMenuItem]) -> Result<(), PlatformError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.menu_items = items.to_vec();
        Ok(())
    }

    fn is_attached(&self) -> bool {
        false
    }
}
