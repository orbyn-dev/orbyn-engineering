//! Native GPUI select dropdown with trigger button, chevron, and popover list.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::read_theme_or_default;
use crate::theme_context::{semantic_tints, to_gpui_hsla};

/// Single selectable option inside [`NativeSelect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
    pub subtitle: Option<SharedString>,
}

impl SelectOption {
    /// Creates an option without a subtitle.
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            subtitle: None,
        }
    }

    /// Attaches an optional secondary description line to this option.
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }
}

type ToggleHandler = Rc<dyn Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static>;
type SelectHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App) + 'static>;

/// Native GPUI dropdown select control with popover menu and active checkmark.
#[derive(IntoElement)]
pub struct NativeSelect {
    id: ElementId,
    options: Vec<SelectOption>,
    selected_value: Option<SharedString>,
    placeholder: SharedString,
    open: bool,
    width_px: Option<f32>,
    on_toggle: Option<ToggleHandler>,
    on_select: Option<SelectHandler>,
}

impl NativeSelect {
    /// Creates a new [`NativeSelect`] with the given options.
    pub fn new(id: impl Into<ElementId>, options: Vec<SelectOption>) -> Self {
        Self {
            id: id.into(),
            options,
            selected_value: None,
            placeholder: SharedString::from("Select…"),
            open: false,
            width_px: None,
            on_toggle: None,
            on_select: None,
        }
    }

    /// Sets the currently selected option value.
    pub fn selected(mut self, value: impl Into<SharedString>) -> Self {
        self.selected_value = Some(value.into());
        self
    }

    /// Sets the placeholder shown when no option matches the current selection.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Controls whether the dropdown popover list is open.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Sets an explicit positive finite width in logical pixels for the trigger and popover.
    pub fn width(mut self, width_px: f32) -> Self {
        if width_px.is_finite() && width_px > 0.0 {
            self.width_px = Some(width_px);
        }
        self
    }

    /// Registers a toggle callback invoked with the next open state when the trigger is clicked.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// Registers a selection callback invoked with the chosen option's `value`.
    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

/// Resolves the trigger label from `options` and `selected_value`, falling back to `placeholder`.
pub fn resolve_selected_label<'a>(
    options: &'a [SelectOption],
    selected_value: Option<&str>,
    placeholder: &'a str,
) -> &'a str {
    let Some(target) = selected_value else {
        return placeholder;
    };
    options
        .iter()
        .find(|opt| opt.value.as_ref() == target)
        .map(|opt| opt.label.as_ref())
        .unwrap_or(placeholder)
}

impl RenderOnce for NativeSelect {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let tints = semantic_tints(theme.mode);
        let hover_bg = to_gpui_hsla(c.hover);

        let selected_label = SharedString::from(
            resolve_selected_label(
                &self.options,
                self.selected_value.as_deref(),
                self.placeholder.as_ref(),
            )
            .to_owned(),
        );
        let is_placeholder = self
            .selected_value
            .as_deref()
            .and_then(|v| self.options.iter().find(|opt| opt.value.as_ref() == v))
            .is_none();

        let next_open = !self.open;
        let chevron = if self.open { "▴" } else { "▾" };

        let mut trigger = div()
            .id("select-trigger")
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(theme.tokens.radii.md))
            .bg(to_gpui_hsla(c.elevated))
            .border_1()
            .border_color(if self.open {
                tints.accent
            } else {
                to_gpui_hsla(c.border_strong)
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .child(
                div()
                    .truncate()
                    .text_size(px(theme.tokens.typography.body))
                    .text_color(to_gpui_hsla(if is_placeholder {
                        c.ink_muted
                    } else {
                        c.ink
                    }))
                    .child(selected_label),
            )
            .child(
                div()
                    .text_size(px(theme.tokens.typography.caption))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(chevron),
            );

        if let Some(on_toggle) = self.on_toggle {
            trigger = trigger.on_click(move |event, window, cx| {
                on_toggle(next_open, event, window, cx);
            });
        }

        let mut root = div().id(self.id).relative().flex().flex_col();
        if let Some(w) = self.width_px {
            root = root.w(px(w));
        }
        root = root.child(trigger);

        if self.open {
            let mut menu = div()
                .occlude()
                .absolute()
                .top(px(36.0))
                .left_0()
                .w_full()
                .p(px(4.0))
                .rounded(px(theme.tokens.radii.md))
                .bg(tints.popover_surface)
                .border_1()
                .border_color(to_gpui_hsla(c.border_strong))
                .flex()
                .flex_col()
                .gap(px(2.0));

            for (idx, option) in self.options.into_iter().enumerate() {
                let is_selected = self
                    .selected_value
                    .as_ref()
                    .is_some_and(|v| v == &option.value);
                let opt_value = option.value.clone();
                let item_id = SharedString::from(format!("select-opt-{idx}-{}", option.value));

                let mut label_col = div().flex().flex_col().gap(px(1.0)).child(
                    div()
                        .text_size(px(theme.tokens.typography.meta))
                        .font_weight(if is_selected {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(to_gpui_hsla(c.ink))
                        .child(option.label),
                );

                if let Some(subtitle) = option.subtitle {
                    label_col = label_col.child(
                        div()
                            .text_size(px(theme.tokens.typography.caption))
                            .text_color(to_gpui_hsla(c.ink_muted))
                            .child(subtitle),
                    );
                }

                let mut row = div()
                    .id(item_id)
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(theme.tokens.radii.sm))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover_bg))
                    .child(label_col)
                    .child(
                        div()
                            .w(px(14.0))
                            .text_size(px(theme.tokens.typography.meta))
                            .text_color(tints.accent)
                            .child(if is_selected { "✓" } else { "" }),
                    );

                if is_selected {
                    row = row.bg(to_gpui_hsla(c.active));
                }

                if let Some(on_select) = self.on_select.as_ref().map(Rc::clone) {
                    row = row.on_click(move |_event, window, cx| {
                        cx.stop_propagation();
                        on_select(&opt_value, window, cx);
                    });
                }

                menu = menu.child(row);
            }

            root = root.child(menu);
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_selected_label_matches_or_falls_back_to_placeholder() {
        let options = vec![
            SelectOption::new("claude", "Claude").subtitle("Anthropic"),
            SelectOption::new("codex", "Codex").subtitle("OpenAI"),
        ];
        assert_eq!(
            resolve_selected_label(&options, Some("codex"), "Choose model"),
            "Codex"
        );
        assert_eq!(
            resolve_selected_label(&options, Some("unknown"), "Choose model"),
            "Choose model"
        );
        assert_eq!(
            resolve_selected_label(&options, None, "Choose model"),
            "Choose model"
        );
    }

    #[test]
    fn width_ignores_non_finite_and_non_positive_values() {
        let sel = NativeSelect::new("s", vec![]).width(f32::NAN).width(-40.0);
        assert_eq!(sel.width_px, None);
        let valid = NativeSelect::new("s2", vec![]).width(220.0);
        assert_eq!(valid.width_px, Some(220.0));
    }
}
