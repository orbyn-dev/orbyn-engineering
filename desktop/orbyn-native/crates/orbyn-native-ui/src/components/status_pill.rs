//! Native GPUI semantic status pill with dot/check indicator and 11px label.

use gpui::{
    App, FontWeight, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeColors, ThemeMode};

use crate::components::read_theme_or_default;
use crate::theme_context::{semantic_tints, to_gpui_hsla};

/// Semantic lifecycle tone for [`StatusPill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusTone {
    Working,
    Done,
    Waiting,
    Failed,
    Preview,
    #[default]
    Idle,
}

impl StatusTone {
    /// All canonical status tones in display order.
    pub const ALL: [Self; 6] = [
        Self::Working,
        Self::Done,
        Self::Waiting,
        Self::Failed,
        Self::Preview,
        Self::Idle,
    ];

    /// Default human-readable label for this tone.
    pub const fn default_label(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Done => "Done",
            Self::Waiting => "Waiting",
            Self::Failed => "Failed",
            Self::Preview => "Preview",
            Self::Idle => "Idle",
        }
    }

    /// Resolves `(indicator_color, bg_tint, text_color, border_color)` for the active theme.
    ///
    /// Status pills are borderless; the fourth tuple slot is transparent for backwards compatibility.
    pub fn colors(self, colors: &ThemeColors) -> (RgbaColor, RgbaColor, RgbaColor, RgbaColor) {
        let accent = match self {
            Self::Working => colors.bot.build,
            Self::Done => colors.success,
            Self::Waiting => colors.warning,
            Self::Failed => colors.danger,
            Self::Preview => colors.bot.research,
            Self::Idle => colors.ink_muted,
        };
        let bg = match self {
            Self::Idle => RgbaColor {
                a: 0.06,
                ..colors.ink_muted
            },
            Self::Failed => RgbaColor { a: 0.09, ..accent },
            _ => RgbaColor { a: 0.10, ..accent },
        };
        let border = RgbaColor::from_hex_alpha(0x00_00_00, 0.0);
        let text = match self {
            Self::Idle => colors.ink_muted,
            _ => accent,
        };
        (accent, bg, text, border)
    }

    /// Resolves `(indicator, bg, text, border)` as GPUI [`Hsla`] using whisper-light fills.
    ///
    /// Status pills are rendered borderless; the fourth tuple slot is transparent for compatibility.
    pub fn hs_colors(self, mode: ThemeMode, colors: &ThemeColors) -> (Hsla, Hsla, Hsla, Hsla) {
        let tints = semantic_tints(mode);
        let transparent = to_gpui_hsla(RgbaColor::from_hex_alpha(0x00_00_00, 0.0));
        let bg = match (self, mode) {
            (Self::Working, ThemeMode::Light) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0x25_63_eb, 0.10))
            }
            (Self::Working, ThemeMode::Dark | ThemeMode::Dim) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0x3b_82_f6, 0.14))
            }
            (Self::Done, ThemeMode::Light) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0x16_a3_4a, 0.10))
            }
            (Self::Done, ThemeMode::Dark | ThemeMode::Dim) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0x22_c5_5e, 0.14))
            }
            (Self::Waiting, ThemeMode::Light) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0xd9_77_06, 0.10))
            }
            (Self::Waiting, ThemeMode::Dark | ThemeMode::Dim) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0xf5_9e_0b, 0.13))
            }
            (Self::Failed, ThemeMode::Light) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0xdc_26_26, 0.09))
            }
            (Self::Failed, ThemeMode::Dark | ThemeMode::Dim) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0xef_44_44, 0.13))
            }
            (Self::Preview, ThemeMode::Light) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0x7c_3a_ed, 0.10))
            }
            (Self::Preview, ThemeMode::Dark | ThemeMode::Dim) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0xa8_55_f7, 0.15))
            }
            (Self::Idle, ThemeMode::Light) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0x00_00_00, 0.05))
            }
            (Self::Idle, ThemeMode::Dark | ThemeMode::Dim) => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0xff_ff_ff, 0.07))
            }
        };

        let fg = match self {
            Self::Working => tints.accent,
            Self::Done => tints.green,
            Self::Waiting => tints.amber,
            Self::Failed => tints.red,
            Self::Preview => tints.purple,
            Self::Idle => to_gpui_hsla(colors.ink_muted),
        };
        (fg, bg, fg, transparent)
    }
}

/// Compact `20px` rounded status badge with a semantic dot or checkmark and `11px` label.
#[derive(IntoElement)]
pub struct StatusPill {
    tone: StatusTone,
    label: Option<SharedString>,
}

impl StatusPill {
    /// Creates a new [`StatusPill`] using the tone's default label.
    pub fn new(tone: StatusTone) -> Self {
        Self { tone, label: None }
    }

    /// Overrides the default label with custom copy.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Returns the effective display label.
    pub fn resolved_label(&self) -> &str {
        self.label
            .as_deref()
            .unwrap_or_else(|| self.tone.default_label())
    }
}

impl RenderOnce for StatusPill {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let (dot_color, bg_color, text_color, _border) =
            self.tone.hs_colors(theme.mode, &theme.tokens.colors);
        let label = self
            .label
            .unwrap_or_else(|| SharedString::from(self.tone.default_label()));

        let indicator = match self.tone {
            StatusTone::Done => div()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(dot_color)
                .child("✓")
                .into_any_element(),
            _ => div()
                .size(px(5.5))
                .rounded_full()
                .bg(dot_color)
                .into_any_element(),
        };

        div()
            .h(px(20.0))
            .px(px(8.0))
            .rounded_full()
            .bg(bg_color)
            .flex()
            .items_center()
            .gap(px(5.0))
            .whitespace_nowrap()
            .child(indicator)
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_color)
                    .child(label),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_native_theme::ThemeMode;

    #[test]
    fn all_status_tones_have_labels_and_valid_theme_colors() {
        assert_eq!(StatusTone::ALL.len(), 6);
        assert_eq!(StatusTone::Working.default_label(), "Working");
        assert_eq!(StatusTone::Done.default_label(), "Done");
        assert_eq!(StatusTone::Waiting.default_label(), "Waiting");
        assert_eq!(StatusTone::Failed.default_label(), "Failed");
        assert_eq!(StatusTone::Preview.default_label(), "Preview");
        assert_eq!(StatusTone::Idle.default_label(), "Idle");

        for mode in ThemeMode::ALL {
            let colors = ThemeColors::for_mode(mode);
            for tone in StatusTone::ALL {
                let (dot, bg, fg, border) = tone.colors(&colors);
                assert!(dot.is_valid());
                assert!(bg.is_valid());
                assert!(fg.is_valid());
                assert!(border.is_valid());
                assert_eq!(border.a, 0.0, "status pills must remain borderless");

                let (_h_dot, h_bg, _h_fg, h_border) = tone.hs_colors(mode, &colors);
                assert!(h_bg.a > 0.0 && h_bg.a <= 0.16);
                assert_eq!(h_border.a, 0.0);
            }
        }
    }

    #[test]
    fn custom_label_overrides_default() {
        let pill = StatusPill::new(StatusTone::Working).label("Building…");
        assert_eq!(pill.resolved_label(), "Building…");
        let default_pill = StatusPill::new(StatusTone::Done);
        assert_eq!(default_pill.resolved_label(), "Done");
    }
}
