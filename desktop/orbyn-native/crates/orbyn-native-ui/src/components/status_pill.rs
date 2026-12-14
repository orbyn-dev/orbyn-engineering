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
            Self::Idle => colors.hover,
            _ => RgbaColor { a: 0.14, ..accent },
        };
        let border = match self {
            Self::Idle => colors.border,
            _ => RgbaColor { a: 0.28, ..accent },
        };
        let text = match self {
            Self::Idle => colors.ink_muted,
            _ => accent,
        };
        (accent, bg, text, border)
    }

    /// Resolves `(indicator, bg, text, border)` as GPUI [`Hsla`] using [`semantic_tints`].
    pub fn hs_colors(self, mode: ThemeMode, colors: &ThemeColors) -> (Hsla, Hsla, Hsla, Hsla) {
        let tints = semantic_tints(mode);
        match self {
            Self::Working => (
                tints.accent,
                tints.accent_bg,
                tints.accent,
                tints.accent_border,
            ),
            Self::Done => (tints.green, tints.green_bg, tints.green, tints.green_border),
            Self::Waiting => (tints.amber, tints.amber_bg, tints.amber, tints.amber_border),
            Self::Failed => (tints.red, tints.red_bg, tints.red, tints.red_border),
            Self::Preview => (
                tints.purple,
                tints.purple_bg,
                tints.purple,
                tints.purple_border,
            ),
            Self::Idle => (
                to_gpui_hsla(colors.ink_muted),
                to_gpui_hsla(colors.hover),
                to_gpui_hsla(colors.ink_muted),
                to_gpui_hsla(colors.border),
            ),
        }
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
        let (dot_color, bg_color, text_color, border_color) =
            self.tone.hs_colors(theme.mode, &theme.tokens.colors);
        let label = self
            .label
            .unwrap_or_else(|| SharedString::from(self.tone.default_label()));

        let indicator = match self.tone {
            StatusTone::Done => div()
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(dot_color)
                .child("✓")
                .into_any_element(),
            _ => div()
                .size(px(6.0))
                .rounded(px(999.0))
                .bg(dot_color)
                .into_any_element(),
        };

        div()
            .h(px(20.0))
            .px(px(8.0))
            .rounded(px(999.0))
            .bg(bg_color)
            .border_1()
            .border_color(border_color)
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
