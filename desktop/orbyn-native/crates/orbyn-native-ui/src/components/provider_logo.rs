//! Native GPUI vector provider marks for all 10 AI providers plus pill badge helper.

use std::f32::consts::TAU;

use gpui::{
    App, Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point,
    RenderOnce, SharedString, Styled, Window, canvas, div, point, px,
};
use orbyn_native_theme::RgbaColor;

use crate::components::read_theme_or_default;
use crate::theme_context::to_gpui_hsla;

/// Supported AI model/agent providers with canonical vector marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Claude,
    Codex,
    Gemini,
    DeepSeek,
    Cursor,
    OpenCode,
    Ollama,
    LmStudio,
    OpenRouter,
    Custom,
}

impl ProviderKind {
    /// All 10 supported providers in canonical display order.
    pub const ALL: [Self; 10] = [
        Self::Claude,
        Self::Codex,
        Self::Gemini,
        Self::DeepSeek,
        Self::Cursor,
        Self::OpenCode,
        Self::Ollama,
        Self::LmStudio,
        Self::OpenRouter,
        Self::Custom,
    ];

    /// Stable lowercase identifier for serialization and element IDs.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::DeepSeek => "deepseek",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
            Self::OpenRouter => "openrouter",
            Self::Custom => "custom",
        }
    }

    /// Human-readable provider display name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Gemini => "Gemini",
            Self::DeepSeek => "DeepSeek",
            Self::Cursor => "Cursor",
            Self::OpenCode => "OpenCode",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::OpenRouter => "OpenRouter",
            Self::Custom => "Custom",
        }
    }

    /// Brand accent color as `0xRRGGBB`, tuned for light or dark surfaces.
    pub const fn accent_hex(self, is_dark: bool) -> u32 {
        match (self, is_dark) {
            (Self::Claude, true) => 0xd9_77_57,
            (Self::Claude, false) => 0xc4_5b_38,
            (Self::Codex, true) => 0x10_a3_7f,
            (Self::Codex, false) => 0x0d_8a_6b,
            (Self::Gemini, true) => 0x60_a5_fa,
            (Self::Gemini, false) => 0x25_63_eb,
            (Self::DeepSeek, true) => 0x4f_8e_f7,
            (Self::DeepSeek, false) => 0x1d_4e_d8,
            (Self::Cursor, true) => 0xe5_e7_eb,
            (Self::Cursor, false) => 0x1f_29_37,
            (Self::OpenCode, true) => 0x38_bd_f8,
            (Self::OpenCode, false) => 0x02_84_c7,
            (Self::Ollama, true) => 0xf3_f4_f6,
            (Self::Ollama, false) => 0x18_18_1b,
            (Self::LmStudio, true) => 0xa7_8b_fa,
            (Self::LmStudio, false) => 0x7c_3a_ed,
            (Self::OpenRouter, true) => 0x81_8c_f8,
            (Self::OpenRouter, false) => 0x4f_46_e5,
            (Self::Custom, true) => 0xfb_bf_24,
            (Self::Custom, false) => 0xd9_77_06,
        }
    }
}

/// Crisp vector provider mark rendered via `gpui::canvas` + `gpui::PathBuilder`.
#[derive(IntoElement)]
pub struct ProviderLogo {
    kind: ProviderKind,
    size_px: f32,
    color_override: Option<RgbaColor>,
}

impl ProviderLogo {
    /// Creates a new [`ProviderLogo`] at the default `16px` size.
    pub fn new(kind: ProviderKind) -> Self {
        Self {
            kind,
            size_px: 16.0,
            color_override: None,
        }
    }

    /// Sets the square bounding size in logical pixels (`8.0..=128.0`, falling back to `16.0` for non-finite inputs).
    pub fn size(mut self, size_px: f32) -> Self {
        self.size_px = if size_px.is_finite() {
            size_px.clamp(8.0, 128.0)
        } else {
            16.0
        };
        self
    }

    /// Overrides the automatic theme-aware brand accent color.
    pub fn color(mut self, color: RgbaColor) -> Self {
        self.color_override = Some(color);
        self
    }
}

fn pt(bounds: Bounds<Pixels>, nx: f32, ny: f32) -> Point<Pixels> {
    point(
        bounds.origin.x + bounds.size.width * nx,
        bounds.origin.y + bounds.size.height * ny,
    )
}

fn paint_stroke(window: &mut Window, builder: PathBuilder, color: Hsla) {
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_provider_mark(
    kind: ProviderKind,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    color: Hsla,
) {
    let unit = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
    let stroke_w = px((unit * 0.095).max(1.2));

    match kind {
        ProviderKind::Claude => {
            // 8-ray starburst
            let mut b = PathBuilder::stroke(stroke_w);
            for i in 0..8 {
                let angle = (i as f32) * (TAU / 8.0);
                let (s, c) = angle.sin_cos();
                let r_inner = if i % 2 == 0 { 0.14 } else { 0.18 };
                let r_outer = if i % 2 == 0 { 0.44 } else { 0.36 };
                b.move_to(pt(bounds, 0.5 + c * r_inner, 0.5 + s * r_inner));
                b.line_to(pt(bounds, 0.5 + c * r_outer, 0.5 + s * r_outer));
            }
            paint_stroke(window, b, color);
        }
        ProviderKind::Codex => {
            // Hexagonal rosette: outer hexagon + inner rotated triangle spokes
            let mut b = PathBuilder::stroke(stroke_w);
            let verts: Vec<_> = (0..6)
                .map(|i| {
                    let a = (i as f32) * (TAU / 6.0) - TAU / 12.0;
                    pt(bounds, 0.5 + 0.40 * a.cos(), 0.5 + 0.40 * a.sin())
                })
                .collect();
            b.add_polygon(&verts, true);
            for i in 0..6 {
                let a = (i as f32) * (TAU / 6.0) - TAU / 12.0;
                let inner = pt(bounds, 0.5 + 0.17 * a.cos(), 0.5 + 0.17 * a.sin());
                b.move_to(inner);
                b.line_to(verts[(i + 1) % 6]);
            }
            paint_stroke(window, b, color);
        }
        ProviderKind::Gemini => {
            // 4-point concave sparkle star
            let mut b = PathBuilder::fill();
            b.move_to(pt(bounds, 0.50, 0.08));
            b.curve_to(pt(bounds, 0.92, 0.50), pt(bounds, 0.56, 0.44));
            b.curve_to(pt(bounds, 0.50, 0.92), pt(bounds, 0.56, 0.56));
            b.curve_to(pt(bounds, 0.08, 0.50), pt(bounds, 0.44, 0.56));
            b.curve_to(pt(bounds, 0.50, 0.08), pt(bounds, 0.44, 0.44));
            b.close();
            paint_stroke(window, b, color);
        }
        ProviderKind::DeepSeek => {
            // Stylized whale body + tail fin
            let mut b = PathBuilder::stroke(stroke_w);
            b.move_to(pt(bounds, 0.16, 0.58));
            b.curve_to(pt(bounds, 0.72, 0.42), pt(bounds, 0.34, 0.20));
            b.curve_to(pt(bounds, 0.72, 0.74), pt(bounds, 0.88, 0.58));
            b.curve_to(pt(bounds, 0.16, 0.58), pt(bounds, 0.38, 0.82));
            b.move_to(pt(bounds, 0.76, 0.54));
            b.line_to(pt(bounds, 0.90, 0.38));
            b.move_to(pt(bounds, 0.76, 0.54));
            b.line_to(pt(bounds, 0.90, 0.68));
            paint_stroke(window, b, color);
        }
        ProviderKind::Cursor => {
            // Isometric cube
            let mut b = PathBuilder::stroke(stroke_w);
            let hex = [
                pt(bounds, 0.50, 0.10),
                pt(bounds, 0.85, 0.30),
                pt(bounds, 0.85, 0.70),
                pt(bounds, 0.50, 0.90),
                pt(bounds, 0.15, 0.70),
                pt(bounds, 0.15, 0.30),
            ];
            b.add_polygon(&hex, true);
            let center = pt(bounds, 0.50, 0.50);
            b.move_to(hex[5]);
            b.line_to(center);
            b.line_to(hex[1]);
            b.move_to(center);
            b.line_to(hex[3]);
            paint_stroke(window, b, color);
        }
        ProviderKind::OpenCode => {
            // Bracketed square
            let mut b = PathBuilder::stroke(stroke_w);
            let outer = [
                pt(bounds, 0.16, 0.16),
                pt(bounds, 0.84, 0.16),
                pt(bounds, 0.84, 0.84),
                pt(bounds, 0.16, 0.84),
            ];
            b.add_polygon(&outer, true);
            b.move_to(pt(bounds, 0.42, 0.36));
            b.line_to(pt(bounds, 0.29, 0.50));
            b.line_to(pt(bounds, 0.42, 0.64));
            b.move_to(pt(bounds, 0.58, 0.36));
            b.line_to(pt(bounds, 0.71, 0.50));
            b.line_to(pt(bounds, 0.58, 0.64));
            paint_stroke(window, b, color);
        }
        ProviderKind::Ollama => {
            // Minimalist llama head silhouette (two ears + rounded face)
            let mut b = PathBuilder::stroke(stroke_w);
            b.move_to(pt(bounds, 0.30, 0.44));
            b.line_to(pt(bounds, 0.28, 0.16));
            b.line_to(pt(bounds, 0.44, 0.34));
            b.line_to(pt(bounds, 0.56, 0.34));
            b.line_to(pt(bounds, 0.72, 0.16));
            b.line_to(pt(bounds, 0.70, 0.44));
            b.curve_to(pt(bounds, 0.50, 0.86), pt(bounds, 0.80, 0.78));
            b.curve_to(pt(bounds, 0.30, 0.44), pt(bounds, 0.20, 0.78));
            b.close();
            paint_stroke(window, b, color);
        }
        ProviderKind::LmStudio => {
            // Terminal/studio box with `>_` prompt
            let mut b = PathBuilder::stroke(stroke_w);
            let box_pts = [
                pt(bounds, 0.14, 0.20),
                pt(bounds, 0.86, 0.20),
                pt(bounds, 0.86, 0.80),
                pt(bounds, 0.14, 0.80),
            ];
            b.add_polygon(&box_pts, true);
            b.move_to(pt(bounds, 0.28, 0.38));
            b.line_to(pt(bounds, 0.44, 0.50));
            b.line_to(pt(bounds, 0.28, 0.62));
            b.move_to(pt(bounds, 0.52, 0.62));
            b.line_to(pt(bounds, 0.72, 0.62));
            paint_stroke(window, b, color);
        }
        ProviderKind::OpenRouter => {
            // Network node: hub + 3 routed branches
            let mut b = PathBuilder::stroke(stroke_w);
            let hub = pt(bounds, 0.50, 0.50);
            let n1 = pt(bounds, 0.20, 0.24);
            let n2 = pt(bounds, 0.82, 0.26);
            let n3 = pt(bounds, 0.50, 0.84);
            b.move_to(hub);
            b.line_to(n1);
            b.move_to(hub);
            b.line_to(n2);
            b.move_to(hub);
            b.line_to(n3);
            for (nx, ny) in [(0.50, 0.50), (0.20, 0.24), (0.82, 0.26), (0.50, 0.84)] {
                let d = 0.065;
                let diamond = [
                    pt(bounds, nx, ny - d),
                    pt(bounds, nx + d, ny),
                    pt(bounds, nx, ny + d),
                    pt(bounds, nx - d, ny),
                ];
                b.add_polygon(&diamond, true);
            }
            paint_stroke(window, b, color);
        }
        ProviderKind::Custom => {
            // Electrical plug: two prongs + body + cord
            let mut b = PathBuilder::stroke(stroke_w);
            b.move_to(pt(bounds, 0.36, 0.14));
            b.line_to(pt(bounds, 0.36, 0.34));
            b.move_to(pt(bounds, 0.64, 0.14));
            b.line_to(pt(bounds, 0.64, 0.34));
            let body = [
                pt(bounds, 0.26, 0.34),
                pt(bounds, 0.74, 0.34),
                pt(bounds, 0.66, 0.64),
                pt(bounds, 0.34, 0.64),
            ];
            b.add_polygon(&body, true);
            b.move_to(pt(bounds, 0.50, 0.64));
            b.line_to(pt(bounds, 0.50, 0.88));
            paint_stroke(window, b, color);
        }
    }
}

impl RenderOnce for ProviderLogo {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let color = self
            .color_override
            .unwrap_or_else(|| RgbaColor::from_hex(self.kind.accent_hex(theme.mode.is_dark())));
        let hsla = to_gpui_hsla(color);
        let kind = self.kind;

        canvas(
            |_bounds, _window, _cx| (),
            move |bounds, _, window, _cx| {
                paint_provider_mark(kind, bounds, window, hsla);
            },
        )
        .size(px(self.size_px))
        .flex_shrink_0()
    }
}

/// Compact pill badge pairing a [`ProviderLogo`] with its label (or custom text).
#[derive(IntoElement)]
pub struct ProviderBadge {
    kind: ProviderKind,
    label: Option<SharedString>,
}

impl ProviderBadge {
    /// Creates a new [`ProviderBadge`] using the provider's canonical label.
    pub fn new(kind: ProviderKind) -> Self {
        Self { kind, label: None }
    }

    /// Overrides the badge text (for example with a specific model name).
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl RenderOnce for ProviderBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let label = self
            .label
            .unwrap_or_else(|| SharedString::from(self.kind.label()));

        div()
            .h(px(22.0))
            .px(px(8.0))
            .rounded(px(999.0))
            .bg(to_gpui_hsla(c.hover))
            .border_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .gap(px(5.0))
            .whitespace_nowrap()
            .child(ProviderLogo::new(self.kind).size(13.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.ink))
                    .child(label),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn provider_kind_all_has_10_unique_providers_with_valid_accents() {
        assert_eq!(ProviderKind::ALL.len(), 10);
        let mut ids = HashSet::new();
        let mut labels = HashSet::new();
        for kind in ProviderKind::ALL {
            assert!(ids.insert(kind.id()), "duplicate provider id {}", kind.id());
            assert!(
                labels.insert(kind.label()),
                "duplicate provider label {}",
                kind.label()
            );
            assert!(RgbaColor::from_hex(kind.accent_hex(true)).is_valid());
            assert!(RgbaColor::from_hex(kind.accent_hex(false)).is_valid());
        }
    }

    #[test]
    fn provider_logo_size_sanitizes_non_finite_and_out_of_range() {
        assert_eq!(
            ProviderLogo::new(ProviderKind::Claude)
                .size(f32::NAN)
                .size_px,
            16.0
        );
        assert_eq!(
            ProviderLogo::new(ProviderKind::Claude)
                .size(f32::INFINITY)
                .size_px,
            16.0
        );
        assert_eq!(
            ProviderLogo::new(ProviderKind::Claude).size(2.0).size_px,
            8.0
        );
        assert_eq!(
            ProviderLogo::new(ProviderKind::Claude).size(400.0).size_px,
            128.0
        );
    }
}
