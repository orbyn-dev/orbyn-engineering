//! Top-level OS platform shell trait and host factory.

use crate::chrome::{OsKind, PlatformInfo, WindowChromeMetrics};
use crate::dialog::FileDialogBridge;
use crate::error::PlatformError;
use crate::menu::MenuBarSpec;
use crate::tray::TrayController;

/// Unified facade for OS-specific window chrome, menu bar, tray, dialogs, and motion.
pub trait PlatformShell: Send + Sync {
    /// Returns the operating system family this shell targets.
    fn os_kind(&self) -> OsKind;
    /// Returns runtime platform metadata including the live reduce-motion preference.
    fn info(&self) -> PlatformInfo;
    /// Returns OS-specific titlebar and backdrop metrics.
    fn chrome_metrics(&self) -> WindowChromeMetrics;
    /// Returns the canonical Orbyn menu bar specification for this OS.
    fn menu_bar_spec(&self) -> MenuBarSpec;
    /// Installs or updates the native OS application menu bar.
    fn install_menu_bar(&self, spec: &MenuBarSpec) -> Result<(), PlatformError>;
    /// Returns the OS system tray / menu bar controller.
    fn tray(&self) -> &dyn TrayController;
    /// Returns the native OS file and folder picker bridge.
    fn file_dialogs(&self) -> &dyn FileDialogBridge;
    /// Queries whether reduced motion is currently preferred.
    fn reduce_motion(&self) -> bool;
}

/// Creates the native [`PlatformShell`] implementation for the current host OS.
pub fn create_platform_shell() -> Box<dyn PlatformShell> {
    #[cfg(target_os = "macos")]
    {
        Box::new(crate::macos::MacOsPlatformShell::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(crate::windows::WindowsPlatformShell::new())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Box::new(crate::fallback::FallbackPlatformShell::current())
    }
}
