//! How the main window's frame is drawn. On macOS the web title bar is the window's only title bar:
//! the native one is merged into it and the traffic lights sit over its left end. On Windows the native
//! title bar and menu bar are gone and the web bar draws Minimize, Maximize and Close too. Other
//! systems keep their native frame until the designs draw window controls for them.

// Only macOS reads `Unified`'s fields outside the tests; Windows matches `Drawn` and the other systems
// keep their native frame.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

/// The web title bar's height, in points (`--titlebar-h` in web/src/styles/tokens.css).
const BAR_HEIGHT: f64 = 44.0;
/// A traffic light's drawn diameter and the bar's left padding the first one starts at (the design's `.lights`).
const LIGHT_DIAMETER: f64 = 12.0;
const LIGHTS_LEFT: f64 = 16.0;
/// AppKit's button frame is 14pt wide around the 12pt dot, so the frame starts 1pt before the dot.
const LIGHT_FRAME_PAD: f64 = (14.0 - LIGHT_DIAMETER) / 2.0;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Frame {
    /// The web bar is the title bar. `x` is the first button's left edge from the window's left. `y` is the
    /// distance from the window's top to the buttons' vertical centre: the windowing layer (tao) treats it so,
    /// which is why it equals half the bar and not the top of a button.
    Unified { x: f64, y: f64 },
    /// The web bar is the title bar and draws Minimize, Maximize and Close. The window has no
    /// native frame or menu bar.
    Drawn,
    /// The system's own title bar and window controls.
    Native,
}

pub fn frame_for(os: &str) -> Frame {
    match os {
        "macos" => Frame::Unified {
            x: LIGHTS_LEFT - LIGHT_FRAME_PAD,
            // On the bar's centre line, with the sidebar toggle, back and forward and the page title.
            y: BAR_HEIGHT / 2.0,
        },
        "windows" => Frame::Drawn,
        _ => Frame::Native,
    }
}

/// Maps a web theme setting to Tauri's native window theme.
/// `"light"` -> `Light`, `"dark"` / `"dim"` -> `Dark`, anything else -> `None`.
pub fn parse_window_theme(theme: &str) -> Option<tauri::Theme> {
    match theme {
        "light" => Some(tauri::Theme::Light),
        "dark" | "dim" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

/// Maps Windows `Personalize\SystemUsesLightTheme` (`0` = dark taskbar, non-zero = light)
/// into a `tauri::Theme` for tray icon contrast.
#[cfg(any(windows, test))]
fn parse_windows_system_uses_light_theme(dword: u32) -> tauri::Theme {
    if dword == 0 {
        tauri::Theme::Dark
    } else {
        tauri::Theme::Light
    }
}

/// Selects the non-macOS tray icon theme: prefers the OS taskbar theme when known so an
/// overridden in-app theme on `"main"` cannot make the Windows tray mark unreadable.
pub fn resolve_tray_theme(
    taskbar_theme: Option<tauri::Theme>,
    window_theme: Option<tauri::Theme>,
) -> tauri::Theme {
    taskbar_theme
        .or(window_theme)
        .unwrap_or(tauri::Theme::Light)
}

/// Reads the OS taskbar theme on Windows (`Personalize\SystemUsesLightTheme`); returns `None` elsewhere.
pub fn taskbar_theme() -> Option<tauri::Theme> {
    #[cfg(windows)]
    {
        use core::ffi::c_void;
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
        };
        use windows_sys::core::w;

        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: `HKEY_CURRENT_USER` is a predefined root handle, `w!(...)` produces valid
        // NUL-terminated UTF-16 pointers, and `value`/`size` point to valid writable stack storage.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut value).cast::<c_void>(),
                &raw mut size,
            )
        };
        if status == ERROR_SUCCESS && size == std::mem::size_of::<u32>() as u32 {
            Some(parse_windows_system_uses_light_theme(value))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Returns the static startup loader document, marking `data-frame="drawn"` when the window uses
/// the borderless Windows frame so Minimize and Close caption controls render across all states.
pub fn startup_document_html(drawn_frame: bool) -> Vec<u8> {
    let html = include_str!("../../loader/index.html");
    if drawn_frame {
        html.replacen(
            "<html lang=\"en\">",
            "<html lang=\"en\" data-frame=\"drawn\">",
            1,
        )
        .into_bytes()
    } else {
        html.as_bytes().to_vec()
    }
}

/// Applies native OS translucency/vibrancy materials to a window (best effort).
pub fn apply_window_effects(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        use tauri::window::{Effect, EffectState, EffectsBuilder};
        let effects = EffectsBuilder::new()
            .effect(Effect::Sidebar)
            .state(EffectState::FollowsWindowActiveState)
            .build();
        let _ = window.set_effects(effects);
    }
    #[cfg(target_os = "windows")]
    {
        use tauri::window::{Effect, EffectsBuilder};
        let mica = EffectsBuilder::new().effect(Effect::Mica).build();
        if window.set_effects(mica).is_err() {
            let acrylic = EffectsBuilder::new().effect(Effect::Acrylic).build();
            let _ = window.set_effects(acrylic);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = window;
}

/// Updates the calling window's native theme and re-applies OS vibrancy effects.
#[tauri::command]
pub fn window_set_theme(window: tauri::WebviewWindow, theme: String) -> Result<(), String> {
    let url = window.url().map_err(|_| "forbidden".to_owned())?;
    if !crate::desktop_origin::is_application(&url) {
        return Err("forbidden".to_owned());
    }
    let parsed = parse_window_theme(&theme);
    window
        .set_theme(parsed)
        .map_err(|error| error.to_string())?;
    apply_window_effects(&window);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_window_theme_maps_known_themes_and_falls_back_to_system() {
        assert_eq!(parse_window_theme("light"), Some(tauri::Theme::Light));
        assert_eq!(parse_window_theme("dark"), Some(tauri::Theme::Dark));
        assert_eq!(parse_window_theme("dim"), Some(tauri::Theme::Dark));
        assert_eq!(parse_window_theme("system"), None);
        assert_eq!(parse_window_theme(""), None);
        assert_eq!(parse_window_theme("unknown"), None);
    }

    #[test]
    fn windows_taskbar_theme_overrides_app_window_theme_and_falls_back_cleanly() {
        assert_eq!(parse_windows_system_uses_light_theme(0), tauri::Theme::Dark);
        assert_eq!(
            parse_windows_system_uses_light_theme(1),
            tauri::Theme::Light
        );
        assert_eq!(
            parse_windows_system_uses_light_theme(2),
            tauri::Theme::Light
        );
        assert_eq!(
            resolve_tray_theme(Some(tauri::Theme::Dark), Some(tauri::Theme::Light)),
            tauri::Theme::Dark
        );
        assert_eq!(
            resolve_tray_theme(Some(tauri::Theme::Light), Some(tauri::Theme::Dark)),
            tauri::Theme::Light
        );
        assert_eq!(
            resolve_tray_theme(None, Some(tauri::Theme::Dark)),
            tauri::Theme::Dark
        );
        assert_eq!(resolve_tray_theme(None, None), tauri::Theme::Light);
    }

    #[test]
    fn startup_document_marks_drawn_frame_for_windows_borderless_controls() {
        let drawn = String::from_utf8(startup_document_html(true)).unwrap();
        assert!(drawn.contains("<html lang=\"en\" data-frame=\"drawn\">"));
        assert!(drawn.contains("id=\"win-minimize\""));
        assert!(drawn.contains("id=\"win-close\""));

        let native = String::from_utf8(startup_document_html(false)).unwrap();
        assert!(native.contains("<html lang=\"en\">"));
        assert!(!native.contains("<html lang=\"en\" data-frame=\"drawn\">"));
    }
}
