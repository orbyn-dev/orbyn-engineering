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

/// Semantic accent, status, and floating-surface tints resolved for a [`ThemeMode`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SemanticTints {
    pub accent: Hsla,
    pub accent_bg: Hsla,
    pub accent_border: Hsla,
    pub green: Hsla,
    pub green_bg: Hsla,
    pub green_border: Hsla,
    pub amber: Hsla,
    pub amber_bg: Hsla,
    pub amber_border: Hsla,
    pub red: Hsla,
    pub red_bg: Hsla,
    pub red_border: Hsla,
    pub purple: Hsla,
    pub purple_bg: Hsla,
    pub purple_border: Hsla,
    pub popover_surface: Hsla,
}

/// Resolves semantic GPUI [`Hsla`] fills, borders, and popover surfaces for `mode`.
pub fn semantic_tints(mode: ThemeMode) -> SemanticTints {
    match mode {
        ThemeMode::Light => SemanticTints {
            accent: to_gpui_hsla(RgbaColor::from_hex(0x1d_4e_d8)),
            accent_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0x3b_82_f6, 0.10)),
            accent_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0x1d_4e_d8, 0.24)),
            green: to_gpui_hsla(RgbaColor::from_hex(0x04_6c_4e)),
            green_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0x10_b9_81, 0.10)),
            green_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0x04_6c_4e, 0.24)),
            amber: to_gpui_hsla(RgbaColor::from_hex(0x8f_50_04)),
            amber_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xf5_9e_0b, 0.09)),
            amber_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xd9_77_06, 0.32)),
            red: to_gpui_hsla(RgbaColor::from_hex(0xc2_20_20)),
            red_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xef_44_44, 0.09)),
            red_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xc2_20_20, 0.24)),
            purple: to_gpui_hsla(RgbaColor::from_hex(0x7c_3a_ed)),
            purple_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0x7c_3a_ed, 0.10)),
            purple_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0x7c_3a_ed, 0.24)),
            popover_surface: to_gpui_hsla(RgbaColor::from_hex_alpha(0xff_ff_ff, 0.94)),
        },
        ThemeMode::Dark => SemanticTints {
            accent: to_gpui_hsla(RgbaColor::from_hex(0x60_a5_fa)),
            accent_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0x3b_82_f6, 0.15)),
            accent_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0x60_a5_fa, 0.30)),
            green: to_gpui_hsla(RgbaColor::from_hex(0x34_d3_99)),
            green_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0x10_b9_81, 0.14)),
            green_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0x34_d3_99, 0.28)),
            amber: to_gpui_hsla(RgbaColor::from_hex(0xfb_bf_24)),
            amber_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xf5_9e_0b, 0.10)),
            amber_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xfb_bf_24, 0.30)),
            red: to_gpui_hsla(RgbaColor::from_hex(0xf0_52_52)),
            red_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xef_44_44, 0.13)),
            red_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xf0_52_52, 0.30)),
            purple: to_gpui_hsla(RgbaColor::from_hex(0xa7_8b_fa)),
            purple_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xa8_55_f7, 0.16)),
            purple_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xa7_8b_fa, 0.32)),
            popover_surface: to_gpui_hsla(RgbaColor::from_hex_alpha(0x141416, 0.94)),
        },
        ThemeMode::Dim => SemanticTints {
            accent: to_gpui_hsla(RgbaColor::from_hex(0x93_c5_fd)),
            accent_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0x3b_82_f6, 0.15)),
            accent_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0x93_c5_fd, 0.30)),
            green: to_gpui_hsla(RgbaColor::from_hex(0x6e_e7_b7)),
            green_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0x10_b9_81, 0.14)),
            green_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0x6e_e7_b7, 0.28)),
            amber: to_gpui_hsla(RgbaColor::from_hex(0xe8_b2_4c)),
            amber_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xdb_9c_24, 0.10)),
            amber_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xda_a2_39, 0.32)),
            red: to_gpui_hsla(RgbaColor::from_hex(0xef_6c_61)),
            red_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xde_45_35, 0.15)),
            red_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xef_6c_61, 0.32)),
            purple: to_gpui_hsla(RgbaColor::from_hex(0xc4_b5_fd)),
            purple_bg: to_gpui_hsla(RgbaColor::from_hex_alpha(0xa8_55_f7, 0.16)),
            purple_border: to_gpui_hsla(RgbaColor::from_hex_alpha(0xc4_b5_fd, 0.30)),
            popover_surface: to_gpui_hsla(RgbaColor::from_hex_alpha(0x1c_1c_20, 0.95)),
        },
    }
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

    /// Returns semantic accent, status, and popover tints for the active mode.
    pub fn tints(&self) -> SemanticTints {
        semantic_tints(self.mode)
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

    #[test]
    fn semantic_tints_cover_all_modes_and_popover_surfaces() {
        for mode in ThemeMode::ALL {
            let ctx = OrbynThemeContext::with_reduce_motion(mode, false);
            let tints = ctx.tints();
            assert_eq!(tints, semantic_tints(mode));
            for color in [
                tints.accent,
                tints.accent_bg,
                tints.accent_border,
                tints.green,
                tints.green_bg,
                tints.green_border,
                tints.amber,
                tints.amber_bg,
                tints.amber_border,
                tints.red,
                tints.red_bg,
                tints.red_border,
                tints.purple,
                tints.purple_bg,
                tints.purple_border,
                tints.popover_surface,
            ] {
                assert!(
                    color.a > 0.0 && color.a <= 1.0,
                    "invalid alpha for {mode:?}: {}",
                    color.a
                );
            }
        }

        let light = semantic_tints(ThemeMode::Light);
        let dark = semantic_tints(ThemeMode::Dark);
        let dim = semantic_tints(ThemeMode::Dim);
        assert!((light.popover_surface.a - 0.94).abs() < 1e-5);
        assert!((dark.popover_surface.a - 0.94).abs() < 1e-5);
        assert!((dim.popover_surface.a - 0.95).abs() < 1e-5);
        assert_eq!(light.amber, to_gpui_hsla(RgbaColor::from_hex(0x8f_50_04)));
        assert_eq!(light.purple, to_gpui_hsla(RgbaColor::from_hex(0x7c_3a_ed)));
        assert_eq!(dark.purple, to_gpui_hsla(RgbaColor::from_hex(0xa7_8b_fa)));
        assert_eq!(dim.purple, to_gpui_hsla(RgbaColor::from_hex(0xc4_b5_fd)));
        assert_ne!(light.popover_surface, dark.popover_surface);
        assert_ne!(dark.popover_surface, dim.popover_surface);
    }
}
