//! Native GPUI pill toggle switch with accent active track and circular white thumb.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};

use crate::components::read_theme_or_default;
use crate::theme_context::{semantic_tints, to_gpui_hsla};

type ChangeHandler = Rc<dyn Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static>;

/// Native GPUI pill toggle switch (`36x20px` track with `16px` white circular thumb).
#[derive(IntoElement)]
pub struct ToggleSwitch {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    disabled: bool,
    on_change: Option<ChangeHandler>,
}

impl ToggleSwitch {
    /// Creates a new [`ToggleSwitch`] with the given scoped element ID and checked state.
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: None,
            disabled: false,
            on_change: None,
        }
    }

    /// Attaches an optional label rendered alongside the pill switch.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Disables pointer interaction and dims the switch when `true`.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Registers a callback invoked with the next toggled state when clicked.
    pub fn on_change(
        mut self,
        handler: impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// Returns whether the switch is currently checked.
    pub const fn is_checked(&self) -> bool {
        self.checked
    }

    /// Returns whether the switch is disabled.
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }
}

fn track_element_id(root_id: &ElementId) -> ElementId {
    ElementId::Name(SharedString::from(format!("{root_id}-track")))
}

fn next_checked_state(checked: bool) -> bool {
    !checked
}

fn track_color(mode: ThemeMode, checked: bool) -> Hsla {
    if checked {
        semantic_tints(mode).accent
    } else {
        match mode {
            ThemeMode::Light => to_gpui_hsla(RgbaColor::from_hex_alpha(0x00_00_00, 0.14)),
            ThemeMode::Dark | ThemeMode::Dim => {
                to_gpui_hsla(RgbaColor::from_hex_alpha(0xff_ff_ff, 0.18))
            }
        }
    }
}

impl RenderOnce for ToggleSwitch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let track_id = track_element_id(&self.id);
        let next_checked = next_checked_state(self.checked);

        let thumb = div()
            .w(px(16.0))
            .h(px(16.0))
            .rounded_full()
            .bg(to_gpui_hsla(RgbaColor::from_hex(0xff_ff_ff)))
            .shadow_sm();

        let mut track = div()
            .id(track_id)
            .w(px(36.0))
            .h(px(20.0))
            .p(px(2.0))
            .rounded_full()
            .bg(track_color(theme.mode, self.checked))
            .flex()
            .items_center()
            .flex_shrink_0();

        track = if self.checked {
            track.justify_end()
        } else {
            track.justify_start()
        };
        track = track.child(thumb);

        let mut root = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(track);

        if let Some(label) = self.label {
            root = root.child(
                div()
                    .text_size(px(theme.tokens.typography.body))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(to_gpui_hsla(c.ink))
                    .child(label),
            );
        }

        if self.disabled {
            root = root.opacity(0.48).cursor_default();
        } else {
            root = root.cursor_pointer();
            if let Some(on_change) = self.on_change {
                root = root.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    on_change(next_checked, event, window, cx);
                });
            }
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_switch_builder_and_next_state_helpers() {
        let off = ToggleSwitch::new("pref-telemetry", false).label("Send metrics");
        assert!(!off.is_checked());
        assert!(!off.is_disabled());
        assert_eq!(off.label.as_deref(), Some("Send metrics"));

        let on = ToggleSwitch::new("pref-telemetry", true)
            .disabled(true)
            .on_change(|_, _, _, _| {});
        assert!(on.is_checked());
        assert!(on.is_disabled());
        assert!(on.on_change.is_some());

        assert!(next_checked_state(false));
        assert!(!next_checked_state(true));
    }

    #[test]
    fn scoped_track_ids_are_distinct_across_instances() {
        let a = ElementId::from("toggle-auto-approve");
        let b = ElementId::from("toggle-reduce-motion");
        assert_ne!(track_element_id(&a), track_element_id(&b));
    }

    #[test]
    fn track_colors_resolve_distinct_checked_and_unchecked_fills() {
        for mode in ThemeMode::ALL {
            let active = track_color(mode, true);
            let inactive = track_color(mode, false);
            assert!(active.a > 0.0 && active.a <= 1.0);
            assert!(inactive.a > 0.0 && inactive.a < 0.25);
            assert_ne!(active, inactive);
        }
    }
}
