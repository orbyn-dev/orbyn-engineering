//! Operating system identity, window backdrop materials, and chrome metrics.

use serde::{Deserialize, Serialize};

use crate::motion::detect_reduce_motion;

/// Host operating system family recognized by Orbyn Native.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OsKind {
    MacOs,
    Windows,
    Linux,
    Other,
}

impl OsKind {
    /// Returns the compile-time target operating system family.
    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "linux")]
        {
            Self::Linux
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            Self::Other
        }
    }

    /// Canonical lowercase OS identifier.
    pub const fn os_name(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Other => std::env::consts::OS,
        }
    }
}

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

/// Detailed compositor backdrop material requested for window chrome surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BackdropMaterial {
    /// macOS sidebar vibrancy (`NSVisualEffectMaterialSidebar`).
    MacOsVibrancySidebar,
    /// Windows 11 DWM Mica backdrop.
    WindowsMica,
    /// Windows 11 DWM Acrylic translucent backdrop.
    WindowsAcrylic,
    /// Solid opaque background (Linux / fallback / high-contrast).
    Solid,
}

impl BackdropMaterial {
    /// Human-readable label for diagnostics and settings UI.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MacOsVibrancySidebar => "macOS Vibrancy Sidebar",
            Self::WindowsMica => "Windows Mica",
            Self::WindowsAcrylic => "Windows Acrylic",
            Self::Solid => "Solid",
        }
    }

    /// Maps the detailed material down to the coarse [`WindowBackdrop`] enum.
    pub const fn to_window_backdrop(self) -> WindowBackdrop {
        match self {
            Self::MacOsVibrancySidebar => WindowBackdrop::MacOsVibrancy,
            Self::WindowsMica | Self::WindowsAcrylic => WindowBackdrop::WindowsMica,
            Self::Solid => WindowBackdrop::Solid,
        }
    }
}

/// OS-specific titlebar and window chrome layout metrics.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowChromeMetrics {
    /// Logical pixel height of the custom titlebar strip.
    pub titlebar_height_px: f32,
    /// Leading horizontal inset in logical pixels (e.g. macOS traffic lights).
    pub leading_inset_px: f32,
    /// Trailing horizontal inset reserved for OS caption buttons (e.g. Windows).
    pub trailing_caption_width_px: f32,
    /// Preferred compositor backdrop material for this OS.
    pub backdrop: BackdropMaterial,
    /// Primary keyboard shortcut modifier glyph (`⌘` on macOS, `Ctrl` elsewhere).
    pub shortcut_glyph: &'static str,
    /// Whether the OS renders a global native menu bar outside the window.
    pub uses_native_menu_bar: bool,
}

impl WindowChromeMetrics {
    /// Returns canonical window chrome metrics for the given operating system.
    pub const fn for_os(os: OsKind) -> Self {
        match os {
            OsKind::MacOs => Self {
                titlebar_height_px: 38.0,
                leading_inset_px: 76.0,
                trailing_caption_width_px: 0.0,
                backdrop: BackdropMaterial::MacOsVibrancySidebar,
                shortcut_glyph: "⌘",
                uses_native_menu_bar: true,
            },
            OsKind::Windows => Self {
                titlebar_height_px: 40.0,
                leading_inset_px: 12.0,
                trailing_caption_width_px: 138.0,
                backdrop: BackdropMaterial::WindowsMica,
                shortcut_glyph: "Ctrl",
                uses_native_menu_bar: false,
            },
            OsKind::Linux | OsKind::Other => Self {
                titlebar_height_px: 40.0,
                leading_inset_px: 12.0,
                trailing_caption_width_px: 0.0,
                backdrop: BackdropMaterial::Solid,
                shortcut_glyph: "Ctrl",
                uses_native_menu_bar: false,
            },
        }
    }

    /// Returns canonical window chrome metrics for the current host OS.
    pub const fn current() -> Self {
        Self::for_os(OsKind::current())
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
        Self::for_os(OsKind::current(), detect_reduce_motion())
    }

    /// Constructs platform metadata for an explicit OS and reduce-motion flag.
    pub const fn for_os(os: OsKind, reduce_motion: bool) -> Self {
        let metrics = WindowChromeMetrics::for_os(os);
        Self {
            os_name: os.os_name(),
            shortcut_modifier: metrics.shortcut_glyph,
            uses_leading_traffic_lights: matches!(os, OsKind::MacOs),
            default_backdrop: metrics.backdrop.to_window_backdrop(),
            reduce_motion_pref: reduce_motion,
        }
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
        self.chrome_metrics().leading_inset_px
    }

    /// Logical pixel height of the window titlebar for this platform.
    pub const fn titlebar_height_px(&self) -> f32 {
        self.chrome_metrics().titlebar_height_px
    }

    /// Returns the full [`WindowChromeMetrics`] matching this platform info.
    pub const fn chrome_metrics(&self) -> WindowChromeMetrics {
        let os = match self.default_backdrop {
            WindowBackdrop::MacOsVibrancy => OsKind::MacOs,
            WindowBackdrop::WindowsMica => OsKind::Windows,
            WindowBackdrop::Solid => OsKind::Linux,
        };
        WindowChromeMetrics::for_os(os)
    }
}
