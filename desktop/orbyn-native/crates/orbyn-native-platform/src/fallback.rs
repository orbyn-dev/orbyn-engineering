//! Fallback platform shell for Linux, unsupported OSes, and headless tests.

use crate::chrome::{OsKind, PlatformInfo, WindowChromeMetrics};
use crate::dialog::{FileDialogBridge, NoopFileDialogBridge};
use crate::error::PlatformError;
use crate::menu::MenuBarSpec;
use crate::motion::detect_reduce_motion;
use crate::shell::PlatformShell;
use crate::tray::{NoopTrayController, TrayController};

/// Headless / fallback [`PlatformShell`] backed by in-memory no-op bridges.
#[derive(Debug)]
pub struct FallbackPlatformShell {
    os: OsKind,
    tray: NoopTrayController,
    dialogs: NoopFileDialogBridge,
}

impl FallbackPlatformShell {
    /// Creates a fallback shell targeting the specified operating system family.
    pub fn new(os: OsKind) -> Self {
        Self {
            os,
            tray: NoopTrayController::new(),
            dialogs: NoopFileDialogBridge,
        }
    }

    /// Creates a fallback shell targeting the current host OS.
    pub fn current() -> Self {
        Self::new(OsKind::current())
    }
}

impl Default for FallbackPlatformShell {
    fn default() -> Self {
        Self::current()
    }
}

impl PlatformShell for FallbackPlatformShell {
    fn os_kind(&self) -> OsKind {
        self.os
    }

    fn info(&self) -> PlatformInfo {
        PlatformInfo::for_os(self.os, self.reduce_motion())
    }

    fn chrome_metrics(&self) -> WindowChromeMetrics {
        WindowChromeMetrics::for_os(self.os)
    }

    fn menu_bar_spec(&self) -> MenuBarSpec {
        MenuBarSpec::default_orbyn(self.os)
    }

    fn install_menu_bar(&self, _spec: &MenuBarSpec) -> Result<(), PlatformError> {
        Ok(())
    }

    fn tray(&self) -> &dyn TrayController {
        &self.tray
    }

    fn file_dialogs(&self) -> &dyn FileDialogBridge {
        &self.dialogs
    }

    fn reduce_motion(&self) -> bool {
        detect_reduce_motion()
    }
}
