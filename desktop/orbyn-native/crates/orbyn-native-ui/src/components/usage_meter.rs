//! Native GPUI usage/quota progress meter with semantic threshold coloring.

use gpui::{
    App, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
    relative,
};
use orbyn_native_theme::{RgbaColor, ThemeColors};

use crate::components::read_theme_or_default;
use crate::theme_context::to_gpui_hsla;

/// Semantic severity tone for [`UsageMeter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterTone {
    Normal,
    Warn,
    Danger,
}

/// Clamps an input percentage into `0.0..=100.0`, mapping non-finite values to `0.0`.
pub fn clamp_percent(pct: f32) -> f32 {
    if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Maps a usage percentage (`0.0..=100.0`) to its semantic [`MeterTone`].
///
/// - `>= 95.0` -> [`MeterTone::Danger`]
/// - `>= 80.0` -> [`MeterTone::Warn`]
/// - otherwise -> [`MeterTone::Normal`]
pub fn tone_for_percent(pct: f32) -> MeterTone {
    let clamped = clamp_percent(pct);
    if clamped >= 95.0 {
        MeterTone::Danger
    } else if clamped >= 80.0 {
        MeterTone::Warn
    } else {
        MeterTone::Normal
    }
}

impl MeterTone {
    /// Resolves the fill color for this tone against `colors`.
    pub const fn fill_color(self, colors: &ThemeColors) -> RgbaColor {
        match self {
            Self::Normal => colors.accent,
            Self::Warn => colors.warning,
            Self::Danger => colors.danger,
        }
    }
}

/// Horizontal `6px` rounded usage meter with optional header label and value readout.
#[derive(IntoElement)]
pub struct UsageMeter {
    percent: f32,
    label: Option<SharedString>,
    value_label: Option<SharedString>,
    tone_override: Option<MeterTone>,
}

impl UsageMeter {
    /// Creates a new [`UsageMeter`] with `percent` clamped into `0.0..=100.0`.
    pub fn new(percent: f32) -> Self {
        Self {
            percent: clamp_percent(percent),
            label: None,
            value_label: None,
            tone_override: None,
        }
    }

    /// Sets the leading label above the meter track.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the trailing value label above the meter track (e.g. `"84% • 42k / 50k"`).
    pub fn value_label(mut self, value_label: impl Into<SharedString>) -> Self {
        self.value_label = Some(value_label.into());
        self
    }

    /// Overrides the automatic threshold tone.
    pub fn tone(mut self, tone: MeterTone) -> Self {
        self.tone_override = Some(tone);
        self
    }

    /// Returns the resolved semantic tone for this meter.
    pub fn resolved_tone(&self) -> MeterTone {
        self.tone_override
            .unwrap_or_else(|| tone_for_percent(self.percent))
    }
}

impl RenderOnce for UsageMeter {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let clamped = clamp_percent(self.percent);
        let tone = self.resolved_tone();
        let fill = tone.fill_color(&c);

        let mut root = div().w_full().flex().flex_col().gap(px(5.0));

        if self.label.is_some() || self.value_label.is_some() {
            let mut header = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0));

            if let Some(label) = self.label {
                header = header.child(
                    div()
                        .text_size(px(theme.tokens.typography.caption))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_gpui_hsla(c.ink))
                        .child(label),
                );
            }
            if let Some(value_label) = self.value_label {
                header = header.child(
                    div()
                        .text_size(px(theme.tokens.typography.caption))
                        .text_color(to_gpui_hsla(if tone == MeterTone::Normal {
                            c.ink_muted
                        } else {
                            fill
                        }))
                        .child(value_label),
                );
            }

            root = root.child(header);
        }

        let fraction = clamped / 100.0;
        let track = div()
            .w_full()
            .h(px(6.0))
            .rounded(px(999.0))
            .bg(to_gpui_hsla(c.hover))
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(relative(fraction))
                    .rounded(px(999.0))
                    .bg(to_gpui_hsla(fill)),
            );

        root.child(track)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_for_percent_respects_thresholds_and_clamps() {
        assert_eq!(tone_for_percent(-10.0), MeterTone::Normal);
        assert_eq!(tone_for_percent(0.0), MeterTone::Normal);
        assert_eq!(tone_for_percent(79.99), MeterTone::Normal);
        assert_eq!(tone_for_percent(80.0), MeterTone::Warn);
        assert_eq!(tone_for_percent(94.99), MeterTone::Warn);
        assert_eq!(tone_for_percent(95.0), MeterTone::Danger);
        assert_eq!(tone_for_percent(100.0), MeterTone::Danger);
        assert_eq!(tone_for_percent(150.0), MeterTone::Danger);
        assert_eq!(tone_for_percent(f32::NAN), MeterTone::Normal);
    }

    #[test]
    fn clamp_percent_bounds_values() {
        assert_eq!(clamp_percent(-5.0), 0.0);
        assert_eq!(clamp_percent(42.5), 42.5);
        assert_eq!(clamp_percent(200.0), 100.0);
        assert_eq!(clamp_percent(f32::INFINITY), 0.0);
    }
}
