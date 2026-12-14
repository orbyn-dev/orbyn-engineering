//! Expressive GPU-accelerated Orbyn Bot Face avatar driven by `gpui::canvas` + `PathBuilder`
//! and deterministic 120fps motion frames from [`crate::motion`].

use gpui::{
    App, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Point, RenderOnce, Styled, Window, canvas,
    point, px,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};

use crate::motion::{BotFaceFrame, evaluate_bot_face_frame};
use crate::theme_context::{OrbynThemeContext, to_gpui_hsla};

/// Semantic role identity for an Orbyn Crew bot face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BotRole {
    #[default]
    Chief,
    Builder,
    Reviewer,
    Researcher,
}

/// Resolved GPUI colors for a [`BotRole`] in a given [`ThemeMode`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotRolePalette {
    pub head: Hsla,
    pub eye: Hsla,
    pub halo: Hsla,
}

impl BotRole {
    /// All four canonical Orbyn Crew roles in display order.
    pub const ALL: [Self; 4] = [Self::Chief, Self::Builder, Self::Reviewer, Self::Researcher];

    /// Human-readable role label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chief => "Chief",
            Self::Builder => "Builder",
            Self::Reviewer => "Reviewer",
            Self::Researcher => "Researcher",
        }
    }

    /// Resolves head, eye, and halo colors matching `native-tokens.json` / `tokens.css`.
    pub fn palette(self, mode: ThemeMode) -> BotRolePalette {
        let halo_alpha = match mode {
            ThemeMode::Light => 0.15,
            ThemeMode::Dark => 0.16,
            ThemeMode::Dim => 0.15,
        };
        let (head_hex, eye_hex) = match (self, mode.is_dark()) {
            (Self::Chief, false) => (0xf5_9e_0b, 0x1c_14_06),
            (Self::Chief, true) => (0xfb_bf_24, 0x1c_14_06),
            (Self::Builder, false) => (0x25_63_eb, 0xff_ff_ff),
            (Self::Builder, true) => (0x3b_82_f6, 0xff_ff_ff),
            (Self::Reviewer, false) => (0x05_96_69, 0xff_ff_ff),
            (Self::Reviewer, true) => (0x10_b9_81, 0xff_ff_ff),
            (Self::Researcher, false) => (0x7c_3a_ed, 0xff_ff_ff),
            (Self::Researcher, true) => (0x8b_5c_f6, 0xff_ff_ff),
        };
        BotRolePalette {
            head: to_gpui_hsla(RgbaColor::from_hex(head_hex)),
            eye: to_gpui_hsla(RgbaColor::from_hex(eye_hex)),
            halo: to_gpui_hsla(RgbaColor::from_hex_alpha(head_hex, halo_alpha)),
        }
    }
}

/// Seven expressive live states for an Orbyn Bot Face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BotExpression {
    #[default]
    Idle,
    Thinking,
    Coding,
    Reviewing,
    Waiting,
    Done,
    Failed,
}

impl BotExpression {
    /// All seven supported bot expressions.
    pub const ALL: [Self; 7] = [
        Self::Idle,
        Self::Thinking,
        Self::Coding,
        Self::Reviewing,
        Self::Waiting,
        Self::Done,
        Self::Failed,
    ];

    /// Short human-readable expression label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Thinking => "Thinking",
            Self::Coding => "Coding",
            Self::Reviewing => "Reviewing",
            Self::Waiting => "Waiting",
            Self::Done => "Done",
            Self::Failed => "Failed",
        }
    }

    /// Canonical animation cycle duration in milliseconds.
    pub const fn cycle_ms(self) -> u64 {
        match self {
            Self::Idle => 4500,
            Self::Thinking => 3200,
            Self::Coding => 2000,
            Self::Reviewing => 2400,
            Self::Waiting => 2600,
            Self::Done => 900,
            Self::Failed => 1800,
        }
    }
}

/// GPU-accelerated vector bot avatar element rendered via `gpui::canvas` + `gpui::PathBuilder`.
#[derive(IntoElement)]
pub struct BotFace {
    role: BotRole,
    expression: BotExpression,
    size_px: f32,
    elapsed_ms: u64,
    reduce_motion: Option<bool>,
}

impl BotFace {
    /// Creates a new `BotFace` for `role` with default 24px size and `Idle` expression.
    pub fn new(role: BotRole) -> Self {
        Self {
            role,
            expression: BotExpression::Idle,
            size_px: 24.0,
            elapsed_ms: 0,
            reduce_motion: None,
        }
    }

    /// Sets the active [`BotExpression`].
    pub fn expression(mut self, expression: BotExpression) -> Self {
        self.expression = expression;
        self
    }

    /// Sets the square avatar dimension in logical pixels (clamped to `12.0..=128.0`, non-finite falls back to `24.0`).
    pub fn size_px(mut self, size_px: f32) -> Self {
        self.size_px = if size_px.is_finite() {
            size_px.clamp(12.0, 128.0)
        } else {
            24.0
        };
        self
    }

    /// Sets the deterministic animation clock in milliseconds.
    pub fn elapsed_ms(mut self, elapsed_ms: u64) -> Self {
        self.elapsed_ms = elapsed_ms;
        self
    }

    /// Overrides the global reduced-motion preference for this face.
    pub fn reduce_motion(mut self, reduce_motion: bool) -> Self {
        self.reduce_motion = Some(reduce_motion);
        self
    }
}

impl RenderOnce for BotFace {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (mode, global_reduce) = cx
            .try_global::<OrbynThemeContext>()
            .map(|theme| (theme.mode, theme.reduce_motion))
            .unwrap_or((ThemeMode::Dark, false));
        let reduce_motion = self.reduce_motion.unwrap_or(global_reduce);
        let palette = self.role.palette(mode);
        let frame = evaluate_bot_face_frame(self.expression, self.elapsed_ms, reduce_motion);
        let role = self.role;
        let size = self.size_px;

        canvas(
            |_bounds, _window, _cx| (),
            move |bounds, (), window, _cx| {
                paint_bot_face(bounds, role, palette, frame, window);
            },
        )
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
    }
}

fn paint_bot_face(
    bounds: Bounds<Pixels>,
    role: BotRole,
    palette: BotRolePalette,
    frame: BotFaceFrame,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);
    let unit = w.min(h);
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let cx = ox + w * 0.5 + frame.translate_x * (unit / 24.0);
    let cy = oy + h * 0.5 + frame.translate_y * (unit / 24.0);
    let r = unit * 0.36 * frame.scale;

    // 1. Halo ring modulated by frame.ring_opacity.
    let mut halo = palette.halo;
    halo.a = (palette.halo.a * (0.6 + frame.ring_opacity)).clamp(0.0, 1.0);
    let mut ring = PathBuilder::stroke(px((unit * 0.075).max(1.0)));
    add_ellipse(&mut ring, cx, cy, unit * 0.45, unit * 0.45);
    if let Ok(path) = ring.build() {
        window.paint_path(path, halo);
    }

    // 2. Role-specific geometric head silhouette.
    let mut head_color = palette.head;
    head_color.a = (head_color.a * frame.opacity).clamp(0.0, 1.0);
    let mut head = PathBuilder::fill();
    match role {
        BotRole::Chief => {
            // Crisp diamond + antenna stem and top dot.
            let pts = [
                pt(cx, cy - r * 1.02),
                pt(cx + r * 1.02, cy),
                pt(cx, cy + r * 1.02),
                pt(cx - r * 1.02, cy),
            ];
            head.add_polygon(&pts, true);
            add_ellipse(&mut head, cx, cy - r * 1.24, r * 0.16, r * 0.16);
        }
        BotRole::Builder => {
            // Notched octagon silhouette.
            let c = r * 0.44;
            let n = r * 0.22;
            let pts = [
                pt(cx - c, cy - r),
                pt(cx - n, cy - r),
                pt(cx, cy - r * 0.84),
                pt(cx + n, cy - r),
                pt(cx + c, cy - r),
                pt(cx + r, cy - c),
                pt(cx + r, cy + c),
                pt(cx + c, cy + r),
                pt(cx - c, cy + r),
                pt(cx - r, cy + c),
                pt(cx - r, cy - c),
            ];
            head.add_polygon(&pts, true);
        }
        BotRole::Reviewer => {
            // Shield silhouette with tapered base.
            head.move_to(pt(cx - r * 0.86, cy - r * 0.84));
            head.line_to(pt(cx + r * 0.86, cy - r * 0.84));
            head.line_to(pt(cx + r * 0.86, cy + r * 0.10));
            head.curve_to(pt(cx, cy + r * 1.04), pt(cx + r * 0.72, cy + r * 0.74));
            head.curve_to(
                pt(cx - r * 0.86, cy + r * 0.10),
                pt(cx - r * 0.72, cy + r * 0.74),
            );
            head.close();
        }
        BotRole::Researcher => {
            // Four-lobe clover head.
            let lobe = r * 0.56;
            let offset = r * 0.44;
            add_ellipse(&mut head, cx - offset, cy - offset * 0.85, lobe, lobe);
            add_ellipse(&mut head, cx + offset, cy - offset * 0.85, lobe, lobe);
            add_ellipse(&mut head, cx - offset, cy + offset * 0.85, lobe, lobe);
            add_ellipse(&mut head, cx + offset, cy + offset * 0.85, lobe, lobe);
        }
    }
    if let Ok(path) = head.build() {
        window.paint_path(path, head_color);
    }

    // Reviewer sleek visor band behind the eyes.
    if role == BotRole::Reviewer {
        let mut visor_color = palette.eye;
        visor_color.a = 0.24 * frame.opacity;
        let vw = r * 0.66;
        let vh = r * 0.22;
        let vy = cy - r * 0.08;
        let mut visor = PathBuilder::fill();
        visor.add_polygon(
            &[
                pt(cx - vw, vy - vh),
                pt(cx + vw, vy - vh),
                pt(cx + vw, vy + vh),
                pt(cx - vw, vy + vh),
            ],
            true,
        );
        if let Ok(path) = visor.build() {
            window.paint_path(path, visor_color);
        }
    }

    // 3. Animated eyes driven by BotFaceFrame.
    let scale_px = unit / 24.0;
    let eye_dx = frame.eye_offset_x * scale_px;
    let eye_dy = frame.eye_offset_y * scale_px;
    let eye_sep = r * 0.36;
    let eye_rx = (r * 0.15).max(1.0);
    let eye_ry = (r * 0.19 * frame.eye_scale_y).max(0.75);
    let eye_y = cy - r * 0.06 + eye_dy;

    let mut eye_color = palette.eye;
    eye_color.a = (eye_color.a * frame.opacity).clamp(0.0, 1.0);
    let mut eyes = PathBuilder::fill();
    add_ellipse(&mut eyes, cx - eye_sep + eye_dx, eye_y, eye_rx, eye_ry);
    add_ellipse(&mut eyes, cx + eye_sep + eye_dx, eye_y, eye_rx, eye_ry);
    if let Ok(path) = eyes.build() {
        window.paint_path(path, eye_color);
    }
}

fn pt(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

fn add_ellipse(builder: &mut PathBuilder, cx: f32, cy: f32, rx: f32, ry: f32) {
    const KAPPA: f32 = 0.552_284_8;
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    builder.move_to(pt(cx + rx, cy));
    builder.cubic_bezier_to(pt(cx, cy + ry), pt(cx + rx, cy + ky), pt(cx + kx, cy + ry));
    builder.cubic_bezier_to(pt(cx - rx, cy), pt(cx - kx, cy + ry), pt(cx - rx, cy + ky));
    builder.cubic_bezier_to(pt(cx, cy - ry), pt(cx - rx, cy - ky), pt(cx - kx, cy - ry));
    builder.cubic_bezier_to(pt(cx + rx, cy), pt(cx + kx, cy - ry), pt(cx + rx, cy - ky));
    builder.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_four_role_palettes_are_distinct_across_light_dark_and_dim() {
        for mode in ThemeMode::ALL {
            let palettes: Vec<_> = BotRole::ALL.iter().map(|r| r.palette(mode)).collect();
            for (idx, p) in palettes.iter().enumerate() {
                assert!((p.head.a - 1.0).abs() < 1e-5);
                assert!((p.eye.a - 1.0).abs() < 1e-5);
                assert!(p.halo.a > 0.1 && p.halo.a < 0.25);
                for other in &palettes[idx + 1..] {
                    assert_ne!(p.head, other.head, "duplicate head color in {mode:?}");
                }
            }
        }

        // Verify Chief uses dark ink eye and Light vs Dark role tints shift as specified.
        let chief_light = BotRole::Chief.palette(ThemeMode::Light);
        let chief_dark = BotRole::Chief.palette(ThemeMode::Dark);
        assert_ne!(chief_light.head, chief_dark.head);
        assert!(chief_light.eye.l < 0.2, "Chief eye must stay dark on amber");
        assert!(
            BotRole::Builder.palette(ThemeMode::Dark).eye.l > 0.9,
            "Builder eye must stay white"
        );
    }

    #[test]
    fn all_seven_expressions_have_labels_and_positive_cycles() {
        assert_eq!(BotExpression::ALL.len(), 7);
        for expr in BotExpression::ALL {
            assert!(!expr.label().is_empty());
            assert!(expr.cycle_ms() >= 500, "{expr:?} cycle too short");
        }
        assert_eq!(BotExpression::Idle.cycle_ms(), 4500);
        assert_eq!(BotExpression::Thinking.cycle_ms(), 3200);
        assert_eq!(BotExpression::Coding.cycle_ms(), 2000);
        assert_eq!(BotExpression::Reviewing.cycle_ms(), 2400);
        assert_eq!(BotExpression::Waiting.cycle_ms(), 2600);
        assert_eq!(BotExpression::Done.cycle_ms(), 900);
        assert_eq!(BotExpression::Failed.cycle_ms(), 1800);
        assert_eq!(BotRole::Chief.label(), "Chief");
        assert_eq!(BotRole::Builder.label(), "Builder");
        assert_eq!(BotRole::Reviewer.label(), "Reviewer");
        assert_eq!(BotRole::Researcher.label(), "Researcher");
    }

    #[test]
    fn bot_face_builder_clamps_size_and_sets_fields() {
        let face = BotFace::new(BotRole::Reviewer)
            .expression(BotExpression::Reviewing)
            .size_px(4.0)
            .elapsed_ms(750)
            .reduce_motion(true);
        assert_eq!(face.role, BotRole::Reviewer);
        assert_eq!(face.expression, BotExpression::Reviewing);
        assert_eq!(face.size_px, 12.0);
        assert_eq!(face.elapsed_ms, 750);
        assert_eq!(face.reduce_motion, Some(true));

        assert_eq!(BotFace::new(BotRole::Chief).size_px(f32::NAN).size_px, 24.0);
        assert_eq!(
            BotFace::new(BotRole::Chief).size_px(f32::INFINITY).size_px,
            24.0
        );
    }
}
