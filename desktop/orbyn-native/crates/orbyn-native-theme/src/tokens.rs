//! Top-level Orbyn theme mode, typography tokens, and unified [`ThemeTokens`] bundle
//! synced with `desktop/orbyn-native/tokens/native-tokens.json`.

use serde::{Deserialize, Serialize};

pub use crate::layout::{LayoutTokens, PaneSizes, RadiusScale, SpacingScale};
pub use crate::palette::{
    BorderColors, BotStateColors, ButtonColors, RoleColors, SemanticColors, ShadowTokens,
    SurfaceColors, TextColors, ThemeColors,
};
use crate::spring::MotionTokens;

/// Supported Orbyn Native visual themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
    Dim,
}

impl ThemeMode {
    /// All canonical Orbyn theme modes in display order.
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Dim];

    /// Human-readable label for UI controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Dim => "Dim",
        }
    }

    /// Stable identifier matching `themes.<id>` in `native-tokens.json`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Dim => "dim",
        }
    }

    /// Cycles Light -> Dark -> Dim -> Light.
    pub const fn next(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Dim,
            Self::Dim => Self::Light,
        }
    }

    /// Returns `true` for dark-surface themes (`Dark` and `Dim`).
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::Dim)
    }
}

/// Canonical Orbyn font families and text sizes (in logical pixels).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TypographyTokens {
    pub ui_font: &'static str,
    pub mono_font: &'static str,
    pub mono_ligatures: bool,
    pub micro: f32,
    pub caption: f32,
    pub meta: f32,
    pub body: f32,
    pub title: f32,
    pub heading: f32,
    pub display: f32,
}

impl TypographyTokens {
    /// Canonical Orbyn typography tokens synced with `meta.fonts` in `native-tokens.json`.
    pub const DEFAULT: Self = Self {
        ui_font: "Geist",
        mono_font: "JetBrains Mono",
        mono_ligatures: false,
        micro: 10.0,
        caption: 11.5,
        meta: 12.0,
        body: 13.0,
        title: 16.0,
        heading: 20.0,
        display: 26.0,
    };
}

impl Default for TypographyTokens {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Canonical icon stroke and style contract (`meta.iconContract` in `native-tokens.json`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct IconContract {
    pub stroke_width_px: f32,
    pub style: &'static str,
}

impl IconContract {
    /// Canonical Orbyn icon contract synced with `meta.iconContract` in `native-tokens.json`.
    pub const DEFAULT: Self = Self {
        stroke_width_px: 1.0,
        style: "crisp-hairline",
    };
}

impl Default for IconContract {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Complete Orbyn theme token bundle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub colors: ThemeColors,
    pub typography: TypographyTokens,
    pub pill_style: &'static str,
    pub icon_contract: IconContract,
    pub spacing: SpacingScale,
    pub radii: RadiusScale,
    pub pane_sizes: PaneSizes,
    pub layout: LayoutTokens,
    pub motion: MotionTokens,
}

impl ThemeTokens {
    /// Canonical pill surface treatment (`meta.pillStyle` in `native-tokens.json`).
    pub const DEFAULT_PILL_STYLE: &'static str = "borderless-soft-fill";

    /// Builds the full token set for `mode`.
    pub fn for_mode(mode: ThemeMode) -> Self {
        let layout = LayoutTokens::default();
        Self {
            mode,
            colors: ThemeColors::for_mode(mode),
            typography: TypographyTokens::default(),
            pill_style: Self::DEFAULT_PILL_STYLE,
            icon_contract: IconContract::default(),
            spacing: layout.spacing,
            radii: layout.radii,
            pane_sizes: layout.pane_sizes,
            layout,
            motion: MotionTokens::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_theme_modes_have_valid_colors_and_distinct_canvases() {
        let mut canvases = HashSet::new();
        for mode in ThemeMode::ALL {
            let tokens = ThemeTokens::for_mode(mode);
            let c = tokens.colors;
            for color in [
                c.canvas,
                c.surface,
                c.elevated,
                c.border,
                c.border_strong,
                c.ink,
                c.ink_muted,
                c.accent,
                c.on_accent,
                c.success,
                c.warning,
                c.danger,
                c.hover,
                c.active,
                c.bot.chief,
                c.bot.build,
                c.bot.designer,
                c.bot.review,
                c.bot.qa,
                c.bot.research,
            ] {
                assert!(color.is_valid(), "invalid color in theme {:?}", mode);
            }
            canvases.insert(c.canvas.to_rgba_u32());
        }
        assert_eq!(
            canvases.len(),
            3,
            "Light, Dark, and Dim must have distinct canvas colors"
        );
    }

    #[test]
    fn primary_and_muted_ink_meet_wcag_aa_contrast_on_canvas() {
        for mode in ThemeMode::ALL {
            let c = ThemeColors::for_mode(mode);
            let primary_ratio = c.ink.contrast_ratio_over(c.canvas);
            assert!(
                primary_ratio >= 10.0,
                "theme {:?} primary ink contrast too low: {primary_ratio:.2}",
                mode
            );
            let muted_ratio = c.ink_muted.contrast_ratio_over(c.canvas);
            assert!(
                muted_ratio >= 4.5,
                "theme {:?} muted ink contrast below WCAG AA 4.5:1: {muted_ratio:.2}",
                mode
            );
            let accent_ratio = c.on_accent.contrast_ratio_over(c.accent);
            assert!(
                accent_ratio >= 10.0,
                "theme {:?} on_accent contrast too low: {accent_ratio:.2}",
                mode
            );
        }
    }

    #[test]
    fn typography_defaults_match_canonical_orbyn_fonts() {
        let typo = TypographyTokens::default();
        assert_eq!(typo.ui_font, "Geist");
        assert_eq!(typo.mono_font, "JetBrains Mono");
        assert!(!typo.mono_ligatures);
        assert!(typo.micro < typo.body && typo.body < typo.heading);
    }
}
