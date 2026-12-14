//! GPUI [`Global`] theme context bridging `orbyn-native-theme` tokens to GPUI color types.

use gpui::{App, BorrowAppContext, Global, Hsla, Rgba};
use orbyn_native_platform::PlatformInfo;
use orbyn_native_theme::{RgbaColor, ThemeMode, ThemeTokens};

/// Converts an Orbyn [`RgbaColor`] into a [`gpui::Rgba`].
pub const fn to_gpui_rgba(color: RgbaColor) -> Rgba {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

/// Converts an Orbyn [`RgbaColor`] into a [`gpui::Hsla`] for GPUI style methods.
pub fn to_gpui_hsla(color: RgbaColor) -> Hsla {
    to_gpui_rgba(color).into()
}

/// Global GPUI theme state holding the active [`ThemeMode`], resolved [`ThemeTokens`],
/// and reduced-motion preference.
#[derive(Debug, Clone)]
pub struct OrbynThemeContext {
    pub mode: ThemeMode,
    pub tokens: ThemeTokens,
    pub reduce_motion: bool,
}

impl Global for OrbynThemeContext {}

impl OrbynThemeContext {
    /// Creates a new theme context initialized with `mode` and host platform motion settings.
    pub fn new(mode: ThemeMode) -> Self {
        let platform = PlatformInfo::current();
        Self {
            mode,
            tokens: ThemeTokens::for_mode(mode),
            reduce_motion: platform.reduce_motion(),
        }
    }

    /// Creates a theme context with an explicit `reduce_motion` flag.
    pub fn with_reduce_motion(mode: ThemeMode, reduce_motion: bool) -> Self {
        Self {
            mode,
            tokens: ThemeTokens::for_mode(mode),
            reduce_motion,
        }
    }

    /// Switches the active theme mode and refreshes all resolved tokens.
    pub fn set_mode(&mut self, mode: ThemeMode) {
        self.mode = mode;
        self.tokens = ThemeTokens::for_mode(mode);
    }

    /// Cycles `Light -> Dark -> Dim -> Light` and returns the new mode.
    pub fn toggle_mode(&mut self) -> ThemeMode {
        let next = self.mode.next();
        self.set_mode(next);
        next
    }

    /// Installs this theme context as a GPUI [`Global`] on `cx`.
    pub fn install(cx: &mut App, mode: ThemeMode) {
        cx.set_global(Self::new(mode));
    }

    /// Reads the active global theme context from `cx`.
    pub fn read(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// Mutably updates the active global theme mode on `cx`.
    pub fn update_mode(cx: &mut App, mode: ThemeMode) {
        cx.update_global::<Self, _>(|theme, _| theme.set_mode(mode));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_context_switches_and_cycles_modes() {
        let mut ctx = OrbynThemeContext::with_reduce_motion(ThemeMode::Light, true);
        assert_eq!(ctx.mode, ThemeMode::Light);
        assert!(ctx.reduce_motion);
        assert!(!ctx.tokens.mode.is_dark());

        assert_eq!(ctx.toggle_mode(), ThemeMode::Dark);
        assert_eq!(ctx.tokens.mode, ThemeMode::Dark);

        assert_eq!(ctx.toggle_mode(), ThemeMode::Dim);
        assert_eq!(ctx.tokens.mode, ThemeMode::Dim);

        ctx.set_mode(ThemeMode::Light);
        assert_eq!(ctx.mode, ThemeMode::Light);
    }

    #[test]
    fn rgba_conversion_preserves_channels() {
        let src = RgbaColor::from_hex_alpha(0x3b_82_f6, 0.5);
        let dst = to_gpui_rgba(src);
        assert!((dst.r - src.r).abs() < 1e-6);
        assert!((dst.g - src.g).abs() < 1e-6);
        assert!((dst.b - src.b).abs() < 1e-6);
        assert!((dst.a - 0.5).abs() < 1e-6);
    }
}
