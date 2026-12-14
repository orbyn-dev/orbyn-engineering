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
