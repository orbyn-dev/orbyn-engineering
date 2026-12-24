//! Canonical macOS AppKit `NSWindowLevel` constants for Orbyn desktop panels and overlays.
//!
//! Z-order: `QUICK_LAUNCHER (3)` < `COMPUTER_OVERLAY (10)` < `POINT_AND_CHAT (20)` <
//! `LIVE_PILL (25)` / `TCC_COMPANION (25)` so emergency Stop stays reachable above every overlay.

/// `NSStatusWindowLevel` (25) — emergency Stop stays reachable above every Orbyn surface.
pub const LIVE_PILL: isize = 25;
/// `NSStatusWindowLevel` (25) — floats above System Settings during TCC drag-to-grant.
pub const TCC_COMPANION: isize = 25;
/// Full-screen Point & Chat selection overlay — below emergency Stop, above floating panels.
pub const POINT_AND_CHAT: isize = 20;
/// Click-through Computer Use annotation `NSPanel` — above normal and floating windows.
pub const COMPUTER_OVERLAY: isize = 10;
/// `NSFloatingWindowLevel` (3) — quick launcher and menu-bar floating surfaces.
pub const QUICK_LAUNCHER: isize = 3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_window_levels_match_appkit_values_and_z_ordering() {
        assert_eq!(
            (
                LIVE_PILL,
                TCC_COMPANION,
                POINT_AND_CHAT,
                COMPUTER_OVERLAY,
                QUICK_LAUNCHER
            ),
            (25, 25, 20, 10, 3)
        );
        const { assert!(QUICK_LAUNCHER < COMPUTER_OVERLAY) };
        const { assert!(COMPUTER_OVERLAY < POINT_AND_CHAT) };
        const { assert!(POINT_AND_CHAT < LIVE_PILL) };
        assert_eq!(TCC_COMPANION, LIVE_PILL);
    }
}
