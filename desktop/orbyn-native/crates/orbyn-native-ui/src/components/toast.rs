//! Native GPUI toast notification cards and stacked container.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeColors};

use crate::components::read_theme_or_default;
use crate::theme_context::to_gpui_hsla;

/// Semantic severity tone for [`Toast`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastTone {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl ToastTone {
    /// All canonical toast tones.
    pub const ALL: [Self; 4] = [Self::Info, Self::Success, Self::Warning, Self::Error];

    /// Short accessible label for this toast tone.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }

    /// Semantic glyph prefix for this tone.
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Info => "i",
            Self::Success => "✓",
            Self::Warning => "!",
            Self::Error => "×",
        }
    }

    /// Resolves the semantic accent color for this tone.
    pub const fn accent_color(self, colors: &ThemeColors) -> RgbaColor {
        match self {
            Self::Info => colors.bot.build,
            Self::Success => colors.success,
            Self::Warning => colors.warning,
            Self::Error => colors.danger,
        }
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Elevated toast notification card with semantic indicator, message, optional action,
/// and dismiss button.
#[derive(IntoElement)]
pub struct Toast {
    id: ElementId,
    tone: ToastTone,
    message: SharedString,
    action_label: Option<SharedString>,
    on_action: Option<ClickHandler>,
    on_dismiss: Option<ClickHandler>,
}

impl Toast {
    /// Creates a new [`Toast`] with the given `id`, `tone`, and `message`.
    pub fn new(
        id: impl Into<ElementId>,
        tone: ToastTone,
        message: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            tone,
            message: message.into(),
            action_label: None,
            on_action: None,
            on_dismiss: None,
        }
    }

    /// Adds an optional inline action button to the toast.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action_label = Some(label.into());
        self.on_action = Some(Rc::new(handler));
        self
    }

    /// Registers a dismiss callback invoked when the close affordance is clicked.
    pub fn on_dismiss(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    /// Returns the tone of this toast.
    pub const fn tone(&self) -> ToastTone {
        self.tone
    }
}

impl RenderOnce for Toast {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let accent = self.tone.accent_color(&c);
        let badge_bg = RgbaColor { a: 0.16, ..accent };
        let hover_bg = to_gpui_hsla(c.hover);

        let indicator = div()
            .size(px(18.0))
            .flex_shrink_0()
            .rounded(px(999.0))
            .bg(to_gpui_hsla(badge_bg))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(to_gpui_hsla(accent))
            .child(self.tone.glyph());

        let mut trailing = div().flex().items_center().gap(px(6.0)).flex_shrink_0();

        if let Some(action_label) = self.action_label {
            let mut action_btn = div()
                .id(SharedString::from(format!("toast-action-{}", self.message)))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(theme.tokens.radii.sm))
                .bg(to_gpui_hsla(c.surface))
                .border_1()
                .border_color(to_gpui_hsla(c.border_strong))
                .text_size(px(theme.tokens.typography.caption))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_gpui_hsla(c.ink))
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .child(action_label);

            if let Some(on_action) = self.on_action {
                action_btn =
                    action_btn.on_click(move |event, window, cx| on_action(event, window, cx));
            }
            trailing = trailing.child(action_btn);
        }

        if let Some(on_dismiss) = self.on_dismiss {
            let dismiss_btn = div()
                .id(SharedString::from(format!(
                    "toast-dismiss-{}",
                    self.message
                )))
                .size(px(20.0))
                .rounded(px(theme.tokens.radii.xs))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .text_color(to_gpui_hsla(c.ink_muted))
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .on_click(move |event, window, cx| on_dismiss(event, window, cx))
                .child("×");
            trailing = trailing.child(dismiss_btn);
        }

        div()
            .id(self.id)
            .occlude()
            .w(px(340.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(theme.tokens.radii.md))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(to_gpui_hsla(c.border_strong))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(indicator)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme.tokens.typography.meta))
                            .text_color(to_gpui_hsla(c.ink))
                            .child(self.message),
                    ),
            )
            .child(trailing)
    }
}

/// Bottom-right stacked overlay container for displaying active [`Toast`] cards.
#[derive(IntoElement)]
pub struct ToastStack {
    toasts: Vec<Toast>,
}

impl ToastStack {
    /// Creates a new [`ToastStack`] from a list of [`Toast`] notifications.
    pub fn new(toasts: Vec<Toast>) -> Self {
        Self { toasts }
    }
}

impl RenderOnce for ToastStack {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut stack = div()
            .absolute()
            .bottom(px(16.0))
            .right(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0));

        for toast in self.toasts {
            stack = stack.child(toast);
        }

        stack
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_native_theme::ThemeMode;

    #[test]
    fn toast_tones_have_distinct_labels_and_valid_colors() {
        assert_eq!(ToastTone::ALL.len(), 4);
        assert_eq!(ToastTone::Info.label(), "Info");
        assert_eq!(ToastTone::Success.label(), "Success");
        assert_eq!(ToastTone::Warning.label(), "Warning");
        assert_eq!(ToastTone::Error.label(), "Error");
        assert_eq!(ToastTone::default(), ToastTone::Info);

        for mode in ThemeMode::ALL {
            let colors = ThemeColors::for_mode(mode);
            for tone in ToastTone::ALL {
                assert!(tone.accent_color(&colors).is_valid());
                assert!(!tone.glyph().is_empty());
            }
        }
    }
}
