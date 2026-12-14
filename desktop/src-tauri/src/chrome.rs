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
}
