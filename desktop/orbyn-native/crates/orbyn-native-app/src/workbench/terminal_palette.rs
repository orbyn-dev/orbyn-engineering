#![forbid(unsafe_code)]
//! Theme-synced ANSI, 256-color, and 24-bit RGB terminal palette resolution.

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use orbyn_native_theme::{RgbaColor, ThemeMode, ThemeTokens};

const ANSI_LIGHT: [u32; 16] = [
    0x1f2328, 0xc22020, 0x046c4e, 0x8f5004, 0x1d4ed8, 0x7c3aed, 0x0891b2, 0x57606a, 0x6e7781,
    0xdc2626, 0x059669, 0xb45309, 0x2563eb, 0x8b5cf6, 0x06b6d4, 0x24292f,
];

const ANSI_DARK: [u32; 16] = [
    0x1c1c1e, 0xf05252, 0x34d399, 0xfbbf24, 0x60a5fa, 0xa78bfa, 0x22d3ee, 0xd4d4d8, 0x71717a,
    0xf87171, 0x6ee7b7, 0xfcd34d, 0x93c5fd, 0xc4b5fd, 0x67e8f9, 0xfafafa,
];

/// Resolved terminal palette derived from [`ThemeTokens`].
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalPalette {
    pub fg: RgbaColor,
    pub bg: RgbaColor,
    pub cursor: RgbaColor,
    pub selection: RgbaColor,
    pub ansi: [RgbaColor; 16],
}

impl TerminalPalette {
    /// Builds a terminal palette matching Orbyn's Light, Dark, or Dim tokens.
    pub fn for_mode(mode: ThemeMode) -> Self {
        let c = ThemeTokens::for_mode(mode).colors;
        let hexes = if mode.is_dark() {
            ANSI_DARK
        } else {
            ANSI_LIGHT
        };
        Self {
            fg: c.ink,
            bg: c.surface,
            cursor: c.accent,
            selection: c.active,
            ansi: hexes.map(RgbaColor::from_hex),
        }
    }

    /// Resolves an `alacritty_terminal` color to an [`RgbaColor`].
    pub fn resolve_color(&self, color: Color, default: RgbaColor) -> RgbaColor {
        match color {
            Color::Spec(rgb) => rgb_to_rgba(rgb),
            Color::Indexed(idx) => self.resolve_indexed(idx),
            Color::Named(named) => match named as usize {
                idx @ 0..=15 => self.ansi[idx],
                idx if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                    .contains(&idx) =>
                {
                    dim_over(self.ansi[idx - NamedColor::DimBlack as usize], self.bg)
                }
                _ => match named {
                    NamedColor::Foreground | NamedColor::BrightForeground => self.fg,
                    NamedColor::Background => self.bg,
                    NamedColor::Cursor => self.cursor,
                    NamedColor::DimForeground => dim_over(self.fg, self.bg),
                    _ => default,
                },
            },
        }
    }

    fn resolve_indexed(&self, idx: u8) -> RgbaColor {
        match idx {
            0..=15 => self.ansi[idx as usize],
            16..=231 => {
                let c = idx - 16;
                let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                RgbaColor::from_u8(step(c / 36), step((c % 36) / 6), step(c % 6), 255)
            }
            232..=255 => {
                let v = 8 + (idx - 232) * 10;
                RgbaColor::from_u8(v, v, v, 255)
            }
        }
    }
}

fn rgb_to_rgba(rgb: Rgb) -> RgbaColor {
    RgbaColor::from_u8(rgb.r, rgb.g, rgb.b, 255)
}

fn dim_over(fg: RgbaColor, bg: RgbaColor) -> RgbaColor {
    RgbaColor { a: 0.65, ..fg }.blend_over(bg)
}

fn resolve_cell_color(
    colors: &Colors,
    pal: &TerminalPalette,
    color: Color,
    default: RgbaColor,
) -> RgbaColor {
    let over = match color {
        Color::Named(n) => colors[n],
        Color::Indexed(i) => colors[i as usize],
        Color::Spec(_) => None,
    };
    over.map(rgb_to_rgba)
        .unwrap_or_else(|| pal.resolve_color(color, default))
}

pub(crate) fn resolve_cell_pair(
    colors: &Colors,
    pal: &TerminalPalette,
    fg_color: Color,
    bg_color: Color,
    flags: Flags,
) -> (RgbaColor, RgbaColor) {
    let mut fg = resolve_cell_color(colors, pal, fg_color, pal.fg);
    let mut bg = resolve_cell_color(colors, pal, bg_color, pal.bg);
    if flags.contains(Flags::DIM) {
        fg = dim_over(fg, bg);
    }
    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    (fg, bg)
}
