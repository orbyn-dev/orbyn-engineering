//! Canonical Orbyn Light, Dark, and Dim theme tokens sourced from `web/src/styles/tokens.css`.

use serde::{Deserialize, Serialize};

use crate::color::RgbaColor;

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

    /// Stable identifier matching `web/src/styles/tokens.css` theme presets.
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

/// Semantic Orbyn Bot role colors (chief, build, designer, review, qa, research).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BotStateColors {
    pub chief: RgbaColor,
    pub build: RgbaColor,
    pub designer: RgbaColor,
    pub review: RgbaColor,
    pub qa: RgbaColor,
    pub research: RgbaColor,
}

/// Core semantic color palette for an Orbyn theme.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThemeColors {
    pub canvas: RgbaColor,
    pub surface: RgbaColor,
    pub elevated: RgbaColor,
    pub border: RgbaColor,
    pub border_strong: RgbaColor,
    pub ink: RgbaColor,
    pub ink_muted: RgbaColor,
    pub accent: RgbaColor,
    pub on_accent: RgbaColor,
    pub success: RgbaColor,
    pub warning: RgbaColor,
    pub danger: RgbaColor,
    pub hover: RgbaColor,
    pub active: RgbaColor,
    pub bot: BotStateColors,
}

impl ThemeColors {
    /// Canonical Orbyn Light palette (`:root` in `web/src/styles/tokens.css`).
    pub const fn light() -> Self {
        Self {
            canvas: RgbaColor::from_hex(0xff_ff_ff),
            surface: RgbaColor::from_hex(0xf6_f6_f6),
            elevated: RgbaColor::from_hex(0xff_ff_ff),
            border: RgbaColor::from_hex_alpha(0x00_00_00, 0.07),
            border_strong: RgbaColor::from_hex_alpha(0x00_00_00, 0.12),
            ink: RgbaColor::from_hex_alpha(0x00_00_00, 0.92),
            ink_muted: RgbaColor::from_hex_alpha(0x00_00_00, 0.60),
            accent: RgbaColor::from_hex(0x11_11_11),
            on_accent: RgbaColor::from_hex(0xff_ff_ff),
            success: RgbaColor::from_hex(0x04_6c_4e),
            warning: RgbaColor::from_hex(0xc2_71_0a),
            danger: RgbaColor::from_hex(0xc2_20_20),
            hover: RgbaColor::from_hex_alpha(0x00_00_00, 0.035),
            active: RgbaColor::from_hex_alpha(0x00_00_00, 0.065),
            bot: BotStateColors {
                chief: RgbaColor::from_hex(0xf5_9e_0b),
                build: RgbaColor::from_hex(0x25_63_eb),
                designer: RgbaColor::from_hex(0xdb_27_77),
                review: RgbaColor::from_hex(0x05_96_69),
                qa: RgbaColor::from_hex(0x08_91_b2),
                research: RgbaColor::from_hex(0x7c_3a_ed),
            },
        }
    }

    /// Canonical Orbyn Dark palette (`:root[data-theme="dark"]`).
    pub const fn dark() -> Self {
        Self {
            canvas: RgbaColor::from_hex(0x0a_0a_0a),
            surface: RgbaColor::from_hex(0x00_00_00),
            elevated: RgbaColor::from_hex(0x141416),
            border: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.075),
            border_strong: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.14),
            ink: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.94),
            ink_muted: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.58),
            accent: RgbaColor::from_hex(0xff_ff_ff),
            on_accent: RgbaColor::from_hex(0x00_00_00),
            success: RgbaColor::from_hex(0x34_d3_99),
            warning: RgbaColor::from_hex(0xfb_bf_24),
            danger: RgbaColor::from_hex(0xf0_52_52),
            hover: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.05),
            active: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.085),
            bot: BotStateColors {
                chief: RgbaColor::from_hex(0xfb_bf_24),
                build: RgbaColor::from_hex(0x3b_82_f6),
                designer: RgbaColor::from_hex(0xec_48_99),
                review: RgbaColor::from_hex(0x10_b9_81),
                qa: RgbaColor::from_hex(0x22_d3_ee),
                research: RgbaColor::from_hex(0x8b_5c_f6),
            },
        }
    }

    /// Canonical Orbyn Dim palette (`:root[data-theme="dark"][data-preset="dim"]`).
    pub const fn dim() -> Self {
        Self {
            canvas: RgbaColor::from_hex(0x161616),
            surface: RgbaColor::from_hex(0x10_10_10),
            elevated: RgbaColor::from_hex(0x22_22_22),
            border: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.08),
            border_strong: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.14),
            ink: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.92),
            ink_muted: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.64),
            accent: RgbaColor::from_hex(0xf2_f2_f2),
            on_accent: RgbaColor::from_hex(0x10_10_10),
            success: RgbaColor::from_hex(0x6e_e7_b7),
            warning: RgbaColor::from_hex(0xe8_b2_4c),
            danger: RgbaColor::from_hex(0xef_6c_61),
            hover: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.04),
            active: RgbaColor::from_hex_alpha(0xff_ff_ff, 0.08),
            bot: BotStateColors {
                chief: RgbaColor::from_hex(0xfb_bf_24),
                build: RgbaColor::from_hex(0x3b_82_f6),
                designer: RgbaColor::from_hex(0xec_48_99),
                review: RgbaColor::from_hex(0x10_b9_81),
                qa: RgbaColor::from_hex(0x22_d3_ee),
                research: RgbaColor::from_hex(0x8b_5c_f6),
            },
        }
    }

    /// Returns the palette for the requested [`ThemeMode`].
    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Dim => Self::dim(),
        }
    }
}

/// Canonical Orbyn font families and text sizes (in logical pixels).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TypographyTokens {
    pub ui_font: &'static str,
    pub mono_font: &'static str,
    pub micro: f32,
    pub caption: f32,
    pub meta: f32,
    pub body: f32,
    pub title: f32,
    pub heading: f32,
    pub display: f32,
}

impl Default for TypographyTokens {
    fn default() -> Self {
        Self {
            ui_font: "Geist",
            mono_font: "JetBrains Mono",
            micro: 10.0,
            caption: 11.5,
            meta: 12.0,
            body: 13.0,
            title: 16.0,
            heading: 20.0,
            display: 26.0,
        }
    }
}

/// Standard spacing scale in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpacingScale {
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
    pub titlebar_height: f32,
    pub sidebar_width: f32,
}

impl Default for SpacingScale {
    fn default() -> Self {
        Self {
            xxs: 2.0,
            xs: 4.0,
            sm: 8.0,
            md: 12.0,
            lg: 16.0,
            xl: 24.0,
            xxl: 32.0,
            titlebar_height: 44.0,
            sidebar_width: 224.0,
        }
    }
}

/// Corner radius scale in logical pixels matching `web/src/styles/tokens.css`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RadiusScale {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub pill: f32,
}

impl Default for RadiusScale {
    fn default() -> Self {
        Self {
            xs: 4.0,
            sm: 6.0,
            md: 8.0,
            lg: 12.0,
            xl: 16.0,
            pill: 999.0,
        }
    }
}

/// Complete Orbyn theme token bundle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub colors: ThemeColors,
    pub typography: TypographyTokens,
    pub spacing: SpacingScale,
    pub radii: RadiusScale,
}

impl ThemeTokens {
    /// Builds the full token set for `mode`.
    pub fn for_mode(mode: ThemeMode) -> Self {
        Self {
            mode,
            colors: ThemeColors::for_mode(mode),
            typography: TypographyTokens::default(),
            spacing: SpacingScale::default(),
            radii: RadiusScale::default(),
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
        assert!(typo.micro < typo.body && typo.body < typo.heading);
    }
}
