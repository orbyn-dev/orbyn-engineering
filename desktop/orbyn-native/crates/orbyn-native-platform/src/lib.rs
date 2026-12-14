//! OS-native platform abstractions for Orbyn Native (backdrop, window chrome,
//! reduced motion preference, system tray, and native file dialogs).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Native window backdrop treatment requested from the OS compositor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WindowBackdrop {
    /// macOS `NSVisualEffectView` vibrancy.
    MacOsVibrancy,
    /// Windows 11 DWM Mica backdrop.
    WindowsMica,
    /// Solid opaque background (Linux / fallback / high-contrast).
    Solid,
}

impl WindowBackdrop {
    /// Human-readable label for diagnostics and status UI.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MacOsVibrancy => "macOS Vibrancy",
            Self::WindowsMica => "Windows Mica",
            Self::Solid => "Solid",
        }
    }
}

/// Runtime platform characteristics used to adapt chrome, shortcuts, and motion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformInfo {
    pub os_name: &'static str,
    pub shortcut_modifier: &'static str,
    pub uses_leading_traffic_lights: bool,
    pub default_backdrop: WindowBackdrop,
    reduce_motion_pref: bool,
}

impl PlatformInfo {
    /// Detects platform metadata for the current host OS.
    pub fn current() -> Self {
        current_platform_info()
    }

    /// Returns `true` when the user or environment prefers reduced motion.
    pub const fn reduce_motion(&self) -> bool {
        self.reduce_motion_pref
    }

    /// Formats a primary keyboard shortcut using the OS modifier (e.g. `⌘K` or `Ctrl+K`).
    pub fn format_shortcut(&self, key: &str) -> String {
        if self.shortcut_modifier == "⌘" {
            format!("⌘{key}")
        } else {
            format!("{}+{key}", self.shortcut_modifier)
        }
    }

    /// Leading titlebar inset in logical pixels to clear macOS traffic-light buttons.
    pub const fn titlebar_leading_inset_px(&self) -> f32 {
        if self.uses_leading_traffic_lights {
            76.0
        } else {
            14.0
        }
    }
}

fn env_prefers_reduce_motion() -> bool {
    std::env::var("ORBYN_REDUCE_MOTION")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

#[cfg(target_os = "macos")]
fn current_platform_info() -> PlatformInfo {
    PlatformInfo {
        os_name: "macos",
        shortcut_modifier: "⌘",
        uses_leading_traffic_lights: true,
        default_backdrop: WindowBackdrop::MacOsVibrancy,
        reduce_motion_pref: env_prefers_reduce_motion(),
    }
}

#[cfg(target_os = "windows")]
fn current_platform_info() -> PlatformInfo {
    PlatformInfo {
        os_name: "windows",
        shortcut_modifier: "Ctrl",
        uses_leading_traffic_lights: false,
        default_backdrop: WindowBackdrop::WindowsMica,
        reduce_motion_pref: env_prefers_reduce_motion(),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn current_platform_info() -> PlatformInfo {
    PlatformInfo {
        os_name: std::env::consts::OS,
        shortcut_modifier: "Ctrl",
        uses_leading_traffic_lights: false,
        default_backdrop: WindowBackdrop::Solid,
        reduce_motion_pref: env_prefers_reduce_motion(),
    }
}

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

/// File type filter for native open/save dialogs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// Options for opening one or more files / folders via a native OS dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub allow_multiple: bool,
    pub can_choose_directories: bool,
    pub filters: Vec<FileFilter>,
}

/// Options for saving a file via a native OS dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveFileOptions {
    pub title: Option<String>,
    pub starting_directory: Option<PathBuf>,
    pub default_name: Option<String>,
    pub filters: Vec<FileFilter>,
}

/// Trait abstracting native OS file/folder pickers.
pub trait FileDialogBridge: Send + Sync {
    /// Prompts the user to pick one or more files/folders.
    fn open_files(&self, options: &OpenFileOptions) -> Result<Vec<PathBuf>, String>;
    /// Prompts the user to choose a save destination path.
    fn save_file(&self, options: &SaveFileOptions) -> Result<Option<PathBuf>, String>;
}

/// No-op file dialog bridge returning empty selections without spawning UI.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopFileDialogBridge;

impl FileDialogBridge for NoopFileDialogBridge {
    fn open_files(&self, _options: &OpenFileOptions) -> Result<Vec<PathBuf>, String> {
        Ok(Vec::new())
    }

    fn save_file(&self, _options: &SaveFileOptions) -> Result<Option<PathBuf>, String> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_platform_info_matches_host_target_os() {
        let info = PlatformInfo::current();

        #[cfg(target_os = "macos")]
        {
            assert_eq!(info.os_name, "macos");
            assert_eq!(info.shortcut_modifier, "⌘");
            assert!(info.uses_leading_traffic_lights);
            assert_eq!(info.default_backdrop, WindowBackdrop::MacOsVibrancy);
            assert_eq!(info.format_shortcut("K"), "⌘K");
            assert!(info.titlebar_leading_inset_px() >= 70.0);
        }

        #[cfg(target_os = "windows")]
        {
            assert_eq!(info.os_name, "windows");
            assert_eq!(info.shortcut_modifier, "Ctrl");
            assert!(!info.uses_leading_traffic_lights);
            assert_eq!(info.default_backdrop, WindowBackdrop::WindowsMica);
            assert_eq!(info.format_shortcut("K"), "Ctrl+K");
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            assert_eq!(info.shortcut_modifier, "Ctrl");
            assert!(!info.uses_leading_traffic_lights);
            assert_eq!(info.default_backdrop, WindowBackdrop::Solid);
            assert_eq!(info.format_shortcut("K"), "Ctrl+K");
        }
    }

    #[test]
    fn noop_bridges_succeed_without_side_effects() {
        let tray = NoopTrayBridge;
        assert!(tray.set_status(TrayStatus::Working).is_ok());
        assert!(tray.set_tooltip("Orbyn Native").is_ok());

        let dialogs = NoopFileDialogBridge;
        assert_eq!(dialogs.open_files(&OpenFileOptions::default()), Ok(vec![]));
        assert_eq!(dialogs.save_file(&SaveFileOptions::default()), Ok(None));
    }

    #[test]
    fn backdrop_labels_are_non_empty() {
        for backdrop in [
            WindowBackdrop::MacOsVibrancy,
            WindowBackdrop::WindowsMica,
            WindowBackdrop::Solid,
        ] {
            assert!(!backdrop.label().is_empty());
        }
    }
}
