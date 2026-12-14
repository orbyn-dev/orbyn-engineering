//! Native GPUI select dropdown with trigger button, chevron, and popover list.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClickEvent, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    canvas, deferred, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};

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
type CloseHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

const MENU_MAX_HEIGHT_PX: f32 = 260.0;

fn popover_surface(mode: ThemeMode) -> Hsla {
    match mode {
        ThemeMode::Light => to_gpui_hsla(RgbaColor::from_hex_alpha(0xff_ff_ff, 0.98)),
        ThemeMode::Dark => to_gpui_hsla(RgbaColor::from_hex_alpha(0x18_18_1b, 0.98)),
        ThemeMode::Dim => to_gpui_hsla(RgbaColor::from_hex_alpha(0x20_20_24, 0.98)),
    }
}

fn popover_border(mode: ThemeMode) -> Hsla {
    match mode {
        ThemeMode::Light => to_gpui_hsla(RgbaColor::from_hex_alpha(0x00_00_00, 0.08)),
        ThemeMode::Dark | ThemeMode::Dim => {
            to_gpui_hsla(RgbaColor::from_hex_alpha(0xff_ff_ff, 0.10))
        }
    }
}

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
    on_close: Option<CloseHandler>,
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
            on_close: None,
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

    /// Registers a dismiss callback invoked when the user clicks outside the open menu.
    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

fn trigger_element_id(root_id: &ElementId) -> ElementId {
    ElementId::Name(SharedString::from(format!("{root_id}-trigger")))
}

fn menu_element_id(root_id: &ElementId) -> ElementId {
    ElementId::Name(SharedString::from(format!("{root_id}-menu")))
}

fn option_element_id(root_id: &ElementId, idx: usize, value: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("{root_id}-opt-{idx}-{value}")))
}

fn next_open_on_trigger(currently_open: bool) -> bool {
    !currently_open
}

fn next_open_on_option_select() -> bool {
    false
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

        let next_open = next_open_on_trigger(self.open);
        let chevron = if self.open { "▴" } else { "▾" };
        let trigger_id = trigger_element_id(&self.id);
        let menu_id = menu_element_id(&self.id);

        let mut trigger = div()
            .id(trigger_id)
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

        let trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_writer = Rc::clone(&trigger_bounds);
        let bounds_probe = canvas(
            |_, _, _| {},
            move |bounds, _, _, _| {
                bounds_writer.set(Some(bounds));
            },
        )
        .absolute()
        .inset_0();

        trigger = trigger.relative().child(bounds_probe);

        if let Some(on_toggle) = self.on_toggle.as_ref().map(Rc::clone) {
            trigger = trigger.on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_toggle(next_open, event, window, cx);
            });
        }

        let root_id = self.id;
        let mut root = div().id(root_id.clone()).relative().flex().flex_col();
        if let Some(w) = self.width_px {
            root = root.w(px(w));
        }
        root = root.child(trigger);

        if self.open {
            let mut menu = div()
                .id(menu_id)
                .occlude()
                .absolute()
                .top(px(36.0))
                .left_0()
                .w_full()
                .max_h(px(MENU_MAX_HEIGHT_PX))
                .overflow_y_scroll()
                .p(px(5.0))
                .rounded(px(14.0))
                .bg(popover_surface(theme.mode))
                .border_1()
                .border_color(popover_border(theme.mode))
                .shadow_md()
                .flex()
                .flex_col()
                .gap(px(2.0));

            if let Some(on_close) = self.on_close.as_ref().map(Rc::clone) {
                let bounds_reader = Rc::clone(&trigger_bounds);
                menu = menu.on_mouse_down_out(move |event, window, cx| {
                    // Clicking the trigger itself toggles closed via `trigger.on_click`;
                    // skip `on_close` here so it cannot race and re-open on mouse-up.
                    if bounds_reader
                        .get()
                        .is_some_and(|b| b.contains(&event.position))
                    {
                        return;
                    }
                    on_close(window, cx);
                });
            }

            for (idx, option) in self.options.into_iter().enumerate() {
                let is_selected = self
                    .selected_value
                    .as_ref()
                    .is_some_and(|v| v == &option.value);
                let opt_value = option.value.clone();
                let item_id = option_element_id(&root_id, idx, option.value.as_ref());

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

                if self.on_select.is_some() || self.on_toggle.is_some() || self.on_close.is_some() {
                    let on_select = self.on_select.as_ref().map(Rc::clone);
                    let on_toggle = self.on_toggle.as_ref().map(Rc::clone);
                    let on_close = self.on_close.as_ref().map(Rc::clone);
                    row = row.on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        if let Some(ref on_select) = on_select {
                            on_select(&opt_value, window, cx);
                        }
                        if let Some(ref on_toggle) = on_toggle {
                            on_toggle(next_open_on_option_select(), event, window, cx);
                        } else if let Some(ref on_close) = on_close {
                            on_close(window, cx);
                        }
                    });
                }

                menu = menu.child(row);
            }

            root = root.child(deferred(menu).with_priority(1));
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

    #[test]
    fn scoped_element_ids_are_distinct_across_select_instances() {
        let provider_id = ElementId::from("composer-provider-select");
        let model_id = ElementId::from("composer-model-select");

        assert_ne!(
            trigger_element_id(&provider_id),
            trigger_element_id(&model_id)
        );
        assert_ne!(menu_element_id(&provider_id), menu_element_id(&model_id));
        assert_ne!(
            option_element_id(&provider_id, 0, "default"),
            option_element_id(&model_id, 0, "default")
        );
        assert_ne!(
            option_element_id(&provider_id, 0, "default"),
            option_element_id(&provider_id, 1, "default")
        );
    }

    #[test]
    fn dropdown_open_close_state_helpers_and_builders_behave_as_expected() {
        assert!(next_open_on_trigger(false));
        assert!(!next_open_on_trigger(true));
        assert!(!next_open_on_option_select());

        let sel = NativeSelect::new("composer-model-select", vec![])
            .open(true)
            .on_close(|_, _| {});
        assert!(sel.open);
        assert!(sel.on_close.is_some());
    }
}
