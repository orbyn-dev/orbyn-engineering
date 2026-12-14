//! Normalized RGBA color representation with alpha blending and WCAG contrast math.

use serde::{Deserialize, Serialize};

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
}
