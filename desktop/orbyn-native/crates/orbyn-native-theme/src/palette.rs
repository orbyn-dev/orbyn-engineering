//! Canonical Light, Dark, and Dim color palettes and shadow tokens synced with
//! `desktop/orbyn-native/tokens/native-tokens.json`.

use serde::{Deserialize, Serialize};

use crate::color::RgbaColor;
use crate::tokens::ThemeMode;

/// Layered surface colors (`themes.<mode>.surfaces`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SurfaceColors {
    pub bg: RgbaColor,
    pub main: RgbaColor,
    pub raise: RgbaColor,
    pub popover: RgbaColor,
    pub sel: RgbaColor,
    pub hover: RgbaColor,
}

/// Hairline and elevated border colors (`themes.<mode>.borders`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BorderColors {
    pub line: RgbaColor,
    pub line2: RgbaColor,
}

/// Four-step text contrast hierarchy (`themes.<mode>.text`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextColors {
    pub t1: RgbaColor,
    pub t2: RgbaColor,
    pub t3: RgbaColor,
    pub t4: RgbaColor,
}

/// Primary button foreground/background pair (`themes.<mode>.button`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ButtonColors {
    pub btn: RgbaColor,
    pub btnt: RgbaColor,
}

/// Semantic accent and status colors (`themes.<mode>.semantic`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SemanticColors {
    pub accent: RgbaColor,
    pub accent_bg: RgbaColor,
    pub accent_border: RgbaColor,
    pub green: RgbaColor,
    pub green_bg: RgbaColor,
    pub green_border: RgbaColor,
    pub amber: RgbaColor,
    pub amber_bg: RgbaColor,
    pub amber_border: RgbaColor,
    pub red: RgbaColor,
    pub red_bg: RgbaColor,
    pub red_border: RgbaColor,
    pub purple: RgbaColor,
    pub purple_bg: RgbaColor,
}

/// Canonical crew role accent colors (`themes.<mode>.roles`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RoleColors {
    pub chief: RgbaColor,
    pub builder: RgbaColor,
    pub reviewer: RgbaColor,
    pub researcher: RgbaColor,
}

/// Elevation shadow definitions (`themes.<mode>.shadows`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ShadowTokens {
    pub popover: &'static str,
    pub sheet: &'static str,
    pub card: &'static str,
}

/// Semantic Orbyn Bot role colors (Phase 0 convenience struct preserved for compatibility).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BotStateColors {
    pub chief: RgbaColor,
    pub build: RgbaColor,
    pub designer: RgbaColor,
    pub review: RgbaColor,
    pub qa: RgbaColor,
    pub research: RgbaColor,
}

/// Complete semantic color and shadow palette for an Orbyn theme.
///
/// Contains both the 1:1 structured token groups from `native-tokens.json` and
/// the Phase 0 convenience fields synced to those canonical values.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ThemeColors {
    // Structured canonical token groups from native-tokens.json
    pub surfaces: SurfaceColors,
    pub borders: BorderColors,
    pub text: TextColors,
    pub button: ButtonColors,
    pub semantic: SemanticColors,
    pub roles: RoleColors,
    pub shadows: ShadowTokens,

    // Phase 0 convenience fields preserved for downstream crate compatibility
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

struct PaletteSpec {
    surfaces: SurfaceColors,
    borders: BorderColors,
    text: TextColors,
    button: ButtonColors,
    semantic: SemanticColors,
    roles: RoleColors,
    shadows: ShadowTokens,
    designer: RgbaColor,
    qa: RgbaColor,
}

impl ThemeColors {
    const fn compose(spec: PaletteSpec) -> Self {
        Self {
            surfaces: spec.surfaces,
            borders: spec.borders,
            text: spec.text,
            button: spec.button,
            semantic: spec.semantic,
            roles: spec.roles,
            shadows: spec.shadows,
            canvas: spec.surfaces.main,
            surface: spec.surfaces.bg,
            elevated: spec.surfaces.popover,
            border: spec.borders.line,
            border_strong: spec.borders.line2,
            ink: spec.text.t1,
            ink_muted: spec.text.t3,
            accent: spec.button.btn,
            on_accent: spec.button.btnt,
            success: spec.semantic.green,
            warning: spec.semantic.amber,
            danger: spec.semantic.red,
            hover: spec.surfaces.hover,
            active: spec.surfaces.sel,
            bot: BotStateColors {
                chief: spec.roles.chief,
                build: spec.roles.builder,
                designer: spec.designer,
                review: spec.roles.reviewer,
                qa: spec.qa,
                research: spec.roles.researcher,
            },
        }
    }

    /// Canonical Orbyn Light palette (`themes.light` in `native-tokens.json`).
    pub const fn light() -> Self {
        Self::compose(PaletteSpec {
            surfaces: SurfaceColors {
                bg: RgbaColor::from_hex(0xf6_f6_f6),
                main: RgbaColor::from_hex(0xff_ff_ff),
                raise: RgbaColor::from_rgb_alpha(0, 0, 0, 0.035),
                popover: RgbaColor::from_rgb_alpha(255, 255, 255, 0.94),
                sel: RgbaColor::from_rgb_alpha(0, 0, 0, 0.065),
                hover: RgbaColor::from_rgb_alpha(0, 0, 0, 0.045),
            },
            borders: BorderColors {
                line: RgbaColor::from_rgb_alpha(0, 0, 0, 0.07),
                line2: RgbaColor::from_rgb_alpha(0, 0, 0, 0.12),
            },
            text: TextColors {
                t1: RgbaColor::from_rgb_alpha(0, 0, 0, 0.92),
                t2: RgbaColor::from_rgb_alpha(0, 0, 0, 0.74),
                t3: RgbaColor::from_rgb_alpha(0, 0, 0, 0.60),
                t4: RgbaColor::from_rgb_alpha(0, 0, 0, 0.44),
            },
            button: ButtonColors {
                btn: RgbaColor::from_hex(0x11_11_11),
                btnt: RgbaColor::from_hex(0xff_ff_ff),
            },
            semantic: SemanticColors {
                accent: RgbaColor::from_hex(0x1d_4e_d8),
                accent_bg: RgbaColor::from_rgb_alpha(59, 130, 246, 0.09),
                accent_border: RgbaColor::from_rgb_alpha(29, 78, 216, 0.24),
                green: RgbaColor::from_hex(0x04_6c_4e),
                green_bg: RgbaColor::from_rgb_alpha(16, 185, 129, 0.09),
                green_border: RgbaColor::from_rgb_alpha(4, 108, 78, 0.24),
                amber: RgbaColor::from_hex(0x8f_50_04),
                amber_bg: RgbaColor::from_rgb_alpha(245, 158, 11, 0.07),
                amber_border: RgbaColor::from_rgb_alpha(217, 119, 6, 0.32),
                red: RgbaColor::from_hex(0xc2_20_20),
                red_bg: RgbaColor::from_rgb_alpha(239, 68, 68, 0.07),
                red_border: RgbaColor::from_rgb_alpha(194, 32, 32, 0.28),
                purple: RgbaColor::from_hex(0x7c_3a_ed),
                purple_bg: RgbaColor::from_rgb_alpha(124, 58, 237, 0.10),
            },
            roles: RoleColors {
                chief: RgbaColor::from_hex(0xf5_9e_0b),
                builder: RgbaColor::from_hex(0x25_63_eb),
                reviewer: RgbaColor::from_hex(0x05_96_69),
                researcher: RgbaColor::from_hex(0x7c_3a_ed),
            },
            shadows: ShadowTokens {
                popover: "0 10px 28px rgba(0, 0, 0, 0.10), 0 1px 3px rgba(0, 0, 0, 0.06)",
                sheet: "0 18px 44px rgba(0, 0, 0, 0.13), 0 2px 6px rgba(0, 0, 0, 0.06)",
                card: "0 1px 2px rgba(0, 0, 0, 0.04)",
            },
            designer: RgbaColor::from_hex(0xdb_27_77),
            qa: RgbaColor::from_hex(0x08_91_b2),
        })
    }

    /// Canonical Orbyn Dark palette (`themes.dark` in `native-tokens.json`).
    pub const fn dark() -> Self {
        Self::compose(PaletteSpec {
            surfaces: SurfaceColors {
                bg: RgbaColor::from_hex(0x00_00_00),
                main: RgbaColor::from_hex(0x0a_0a_0a),
                raise: RgbaColor::from_rgb_alpha(255, 255, 255, 0.05),
                popover: RgbaColor::from_rgb_alpha(20, 20, 22, 0.94),
                sel: RgbaColor::from_rgb_alpha(255, 255, 255, 0.085),
                hover: RgbaColor::from_rgb_alpha(255, 255, 255, 0.06),
            },
            borders: BorderColors {
                line: RgbaColor::from_rgb_alpha(255, 255, 255, 0.075),
                line2: RgbaColor::from_rgb_alpha(255, 255, 255, 0.14),
            },
            text: TextColors {
                t1: RgbaColor::from_rgb_alpha(255, 255, 255, 0.94),
                t2: RgbaColor::from_rgb_alpha(255, 255, 255, 0.74),
                t3: RgbaColor::from_rgb_alpha(255, 255, 255, 0.58),
                t4: RgbaColor::from_rgb_alpha(255, 255, 255, 0.42),
            },
            button: ButtonColors {
                btn: RgbaColor::from_hex(0xff_ff_ff),
                btnt: RgbaColor::from_hex(0x00_00_00),
            },
            semantic: SemanticColors {
                accent: RgbaColor::from_hex(0x60_a5_fa),
                accent_bg: RgbaColor::from_rgb_alpha(59, 130, 246, 0.13),
                accent_border: RgbaColor::from_rgb_alpha(96, 165, 250, 0.32),
                green: RgbaColor::from_hex(0x34_d3_99),
                green_bg: RgbaColor::from_rgb_alpha(16, 185, 129, 0.12),
                green_border: RgbaColor::from_rgb_alpha(52, 211, 153, 0.28),
                amber: RgbaColor::from_hex(0xfb_bf_24),
                amber_bg: RgbaColor::from_rgb_alpha(245, 158, 11, 0.08),
                amber_border: RgbaColor::from_rgb_alpha(251, 191, 36, 0.30),
                red: RgbaColor::from_hex(0xf0_52_52),
                red_bg: RgbaColor::from_rgb_alpha(239, 68, 68, 0.10),
                red_border: RgbaColor::from_rgb_alpha(240, 82, 82, 0.34),
                purple: RgbaColor::from_hex(0xa7_8b_fa),
                purple_bg: RgbaColor::from_rgb_alpha(139, 92, 246, 0.14),
            },
            roles: RoleColors {
                chief: RgbaColor::from_hex(0xfb_bf_24),
                builder: RgbaColor::from_hex(0x3b_82_f6),
                reviewer: RgbaColor::from_hex(0x10_b9_81),
                researcher: RgbaColor::from_hex(0x8b_5c_f6),
            },
            shadows: ShadowTokens {
                popover: "0 12px 32px rgba(0, 0, 0, 0.62), 0 0 0 1px rgba(255, 255, 255, 0.06)",
                sheet: "0 22px 48px rgba(0, 0, 0, 0.72), 0 0 0 1px rgba(255, 255, 255, 0.07)",
                card: "0 0 0 1px rgba(255, 255, 255, 0.05)",
            },
            designer: RgbaColor::from_hex(0xec_48_99),
            qa: RgbaColor::from_hex(0x22_d3_ee),
        })
    }

    /// Canonical Orbyn Dim palette (`themes.dim` in `native-tokens.json`).
    pub const fn dim() -> Self {
        Self::compose(PaletteSpec {
            surfaces: SurfaceColors {
                bg: RgbaColor::from_hex(0x10_10_10),
                main: RgbaColor::from_hex(0x161616),
                raise: RgbaColor::from_rgb_alpha(255, 255, 255, 0.04),
                popover: RgbaColor::from_rgb_alpha(28, 28, 32, 0.95),
                sel: RgbaColor::from_rgb_alpha(255, 255, 255, 0.08),
                hover: RgbaColor::from_rgb_alpha(255, 255, 255, 0.055),
            },
            borders: BorderColors {
                line: RgbaColor::from_rgb_alpha(255, 255, 255, 0.08),
                line2: RgbaColor::from_rgb_alpha(255, 255, 255, 0.14),
            },
            text: TextColors {
                t1: RgbaColor::from_rgb_alpha(255, 255, 255, 0.92),
                t2: RgbaColor::from_rgb_alpha(255, 255, 255, 0.78),
                t3: RgbaColor::from_rgb_alpha(255, 255, 255, 0.64),
                t4: RgbaColor::from_rgb_alpha(255, 255, 255, 0.48),
            },
            button: ButtonColors {
                btn: RgbaColor::from_hex(0xf2_f2_f2),
                btnt: RgbaColor::from_hex(0x10_10_10),
            },
            semantic: SemanticColors {
                accent: RgbaColor::from_hex(0x93_c5_fd),
                accent_bg: RgbaColor::from_rgb_alpha(59, 130, 246, 0.13),
                accent_border: RgbaColor::from_rgb_alpha(147, 197, 253, 0.32),
                green: RgbaColor::from_hex(0x6e_e7_b7),
                green_bg: RgbaColor::from_rgb_alpha(16, 185, 129, 0.12),
                green_border: RgbaColor::from_rgb_alpha(110, 231, 183, 0.28),
                amber: RgbaColor::from_hex(0xea_b3_4b),
                amber_bg: RgbaColor::from_rgb_alpha(219, 162, 36, 0.10),
                amber_border: RgbaColor::from_rgb_alpha(217, 165, 59, 0.32),
                red: RgbaColor::from_hex(0xf1_68_60),
                red_bg: RgbaColor::from_rgb_alpha(222, 68, 59, 0.14),
                red_border: RgbaColor::from_rgb_alpha(248, 113, 113, 0.32),
                purple: RgbaColor::from_hex(0xc4_b5_fd),
                purple_bg: RgbaColor::from_rgb_alpha(139, 92, 246, 0.14),
            },
            roles: RoleColors {
                chief: RgbaColor::from_hex(0xfb_bf_24),
                builder: RgbaColor::from_hex(0x3b_82_f6),
                reviewer: RgbaColor::from_hex(0x10_b9_81),
                researcher: RgbaColor::from_hex(0x8b_5c_f6),
            },
            shadows: ShadowTokens {
                popover: "0 12px 30px rgba(0, 0, 0, 0.48), 0 0 0 1px rgba(255, 255, 255, 0.06)",
                sheet: "0 20px 44px rgba(0, 0, 0, 0.56), 0 0 0 1px rgba(255, 255, 255, 0.07)",
                card: "0 0 0 1px rgba(255, 255, 255, 0.05)",
            },
            designer: RgbaColor::from_hex(0xec_48_99),
            qa: RgbaColor::from_hex(0x22_d3_ee),
        })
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
