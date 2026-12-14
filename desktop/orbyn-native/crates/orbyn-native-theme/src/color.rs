//! Normalized RGBA color representation, CSS color parsing, alpha blending,
//! and WCAG contrast math.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Error returned when parsing a CSS `#RRGGBB` or `rgba(r, g, b, a)` color string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorParseError {
    /// The input did not match `#RRGGBB` or `rgba(...)`.
    UnsupportedFormat(String),
    /// A hex color had an invalid length or non-hex digits.
    InvalidHex(String),
    /// An `rgba(...)` color did not have 4 comma-separated components.
    InvalidComponentCount { found: usize },
    /// An RGB channel (`0..=255`) failed to parse.
    InvalidChannel(String),
    /// An alpha component (`0.0..=1.0`) failed to parse or was out of range.
    InvalidAlpha(String),
}

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat(s) => write!(f, "unsupported CSS color format: {s:?}"),
            Self::InvalidHex(s) => write!(f, "invalid #RRGGBB hex color: {s:?}"),
            Self::InvalidComponentCount { found } => {
                write!(f, "expected 4 rgba() components, found {found}")
            }
            Self::InvalidChannel(s) => write!(f, "invalid RGB channel (expected 0..=255): {s:?}"),
            Self::InvalidAlpha(s) => write!(f, "invalid alpha value (expected 0.0..=1.0): {s:?}"),
        }
    }
}

impl std::error::Error for ColorParseError {}

/// Parses a CSS `#RRGGBB` or `rgba(r, g, b, a)` string into an [`RgbaColor`].
pub fn parse_css_color(input: &str) -> Result<RgbaColor, ColorParseError> {
    let trimmed = input.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ColorParseError::InvalidHex(trimmed.to_owned()));
        }
        let rgb = u32::from_str_radix(hex, 16)
            .map_err(|_| ColorParseError::InvalidHex(trimmed.to_owned()))?;
        return Ok(RgbaColor::from_hex(rgb));
    }

    if let Some(inner) = trimmed
        .strip_prefix("rgba(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 4 {
            return Err(ColorParseError::InvalidComponentCount { found: parts.len() });
        }
        let r = parts[0]
            .parse::<u8>()
            .map_err(|_| ColorParseError::InvalidChannel(parts[0].to_owned()))?;
        let g = parts[1]
            .parse::<u8>()
            .map_err(|_| ColorParseError::InvalidChannel(parts[1].to_owned()))?;
        let b = parts[2]
            .parse::<u8>()
            .map_err(|_| ColorParseError::InvalidChannel(parts[2].to_owned()))?;
        let a = parts[3]
            .parse::<f32>()
            .map_err(|_| ColorParseError::InvalidAlpha(parts[3].to_owned()))?;
        if !a.is_finite() || !(0.0..=1.0).contains(&a) {
            return Err(ColorParseError::InvalidAlpha(parts[3].to_owned()));
        }
        return Ok(RgbaColor {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        });
    }

    Err(ColorParseError::UnsupportedFormat(trimmed.to_owned()))
}

/// Linear-channel-independent sRGB color with normalized `[0.0, 1.0]` channels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RgbaColor {
    /// Creates an opaque color from a `0xRRGGBB` hex literal.
    pub const fn from_hex(rgb: u32) -> Self {
        Self::from_hex_alpha(rgb, 1.0)
    }

    /// Creates a color from a `0xRRGGBB` hex literal and alpha in `[0.0, 1.0]`.
    pub const fn from_hex_alpha(rgb: u32, a: f32) -> Self {
        let r = ((rgb >> 16) & 0xff) as f32 / 255.0;
        let g = ((rgb >> 8) & 0xff) as f32 / 255.0;
        let b = (rgb & 0xff) as f32 / 255.0;
        Self { r, g, b, a }
    }

    /// Creates a color from 8-bit `r, g, b, a` channels.
    pub const fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    /// Creates a color from 8-bit `r, g, b` channels and normalized alpha `a` in `[0.0, 1.0]`.
    pub const fn from_rgb_alpha(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    /// Parses a CSS `#RRGGBB` or `rgba(r, g, b, a)` color string.
    pub fn parse_css(input: &str) -> Result<Self, ColorParseError> {
        parse_css_color(input)
    }

    /// Returns `true` when every channel is finite and within `[0.0, 1.0]`.
    pub fn is_valid(self) -> bool {
        [self.r, self.g, self.b, self.a]
            .into_iter()
            .all(|c| c.is_finite() && (0.0..=1.0).contains(&c))
    }

    /// Composites `self` over an opaque `background` using standard Porter-Duff source-over.
    pub fn blend_over(self, background: Self) -> Self {
        let a = self.a.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        Self {
            r: self.r * a + background.r * inv,
            g: self.g * a + background.g * inv,
            b: self.b * a + background.b * inv,
            a: 1.0,
        }
    }

    /// Computes WCAG 2.x relative luminance (`[0.0, 1.0]`) assuming an opaque sRGB color.
    pub fn relative_luminance(self) -> f32 {
        fn linearize(c: f32) -> f32 {
            let c = c.clamp(0.0, 1.0);
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linearize(self.r) + 0.7152 * linearize(self.g) + 0.0722 * linearize(self.b)
    }

    /// Computes WCAG 2.x contrast ratio of `self` rendered over `background`.
    pub fn contrast_ratio_over(self, background: Self) -> f32 {
        let fg = self.blend_over(background);
        let l1 = fg.relative_luminance();
        let l2 = background.relative_luminance();
        let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }

    /// Packs into `0xRRGGBBAA`.
    pub fn to_rgba_u32(self) -> u32 {
        let r = (self.r.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (self.g.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (self.b.clamp(0.0, 1.0) * 255.0).round() as u32;
        let a = (self.a.clamp(0.0, 1.0) * 255.0).round() as u32;
        (r << 24) | (g << 16) | (b << 8) | a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_conversion_and_packing_round_trip() {
        let color = RgbaColor::from_hex(0x25_63_eb);
        assert!(color.is_valid());
        assert_eq!(color.to_rgba_u32(), 0x25_63_eb_ff);
    }

    #[test]
    fn black_on_white_contrast_is_21_to_1() {
        let black = RgbaColor::from_hex(0x00_00_00);
        let white = RgbaColor::from_hex(0xff_ff_ff);
        let ratio = black.contrast_ratio_over(white);
        assert!((ratio - 21.0).abs() < 0.01, "expected ~21.0, got {ratio}");
    }

    #[test]
    fn parse_css_color_supports_hex_and_rgba() {
        let hex = parse_css_color("  #1d4ed8 ").expect("valid hex");
        assert_eq!(hex, RgbaColor::from_hex(0x1d_4e_d8));

        let rgba = parse_css_color("rgba(59, 130, 246, 0.09)").expect("valid rgba");
        assert!((rgba.r - 59.0 / 255.0).abs() < 1e-6);
        assert!((rgba.g - 130.0 / 255.0).abs() < 1e-6);
        assert!((rgba.b - 246.0 / 255.0).abs() < 1e-6);
        assert!((rgba.a - 0.09).abs() < 1e-6);
    }

    #[test]
    fn parse_css_color_rejects_malformed_inputs() {
        assert!(matches!(
            parse_css_color("hsl(0, 0%, 50%)"),
            Err(ColorParseError::UnsupportedFormat(_))
        ));
        assert!(matches!(
            parse_css_color("#fff"),
            Err(ColorParseError::InvalidHex(_))
        ));
        assert!(matches!(
            parse_css_color("#zzzzzz"),
            Err(ColorParseError::InvalidHex(_))
        ));
        assert!(matches!(
            parse_css_color("#+12345"),
            Err(ColorParseError::InvalidHex(_))
        ));
        assert!(matches!(
            parse_css_color("rgba(0, 0, 0)"),
            Err(ColorParseError::InvalidComponentCount { found: 3 })
        ));
        assert!(matches!(
            parse_css_color("rgba(256, 0, 0, 0.5)"),
            Err(ColorParseError::InvalidChannel(_))
        ));
        assert!(matches!(
            parse_css_color("rgba(0, 0, 0, 1.5)"),
            Err(ColorParseError::InvalidAlpha(_))
        ));
        assert!(matches!(
            parse_css_color("rgba(0, 0, 0, -0.1)"),
            Err(ColorParseError::InvalidAlpha(_))
        ));
        assert!(matches!(
            parse_css_color("rgba(0, 0, 0, NaN)"),
            Err(ColorParseError::InvalidAlpha(_))
        ));
    }
}
