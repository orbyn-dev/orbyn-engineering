//! Native GPUI segmented control with pill track and elevated active segment.

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::read_theme_or_default;
use crate::theme_context::to_gpui_hsla;

/// Single option inside a [`SegmentedControl`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentOption {
    pub id: SharedString,
    pub label: SharedString,
}

impl SegmentOption {
    /// Creates a new [`SegmentOption`].
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

type SelectHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App) + 'static>;

/// Multi-option segmented control with an elevated active segment pill.
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    options: Vec<SegmentOption>,
    selected_id: SharedString,
    pill: bool,
    on_select: Option<SelectHandler>,
}

impl SegmentedControl {
    /// Creates a new [`SegmentedControl`] with the given options and active `selected_id`.
    pub fn new(
        id: impl Into<ElementId>,
        options: Vec<SegmentOption>,
        selected_id: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            options,
            selected_id: selected_id.into(),
            pill: false,
            on_select: None,
        }
    }

    /// Uses fully rounded pill corners instead of standard rounded corners when `true`.
    pub fn pill(mut self, pill: bool) -> Self {
        self.pill = pill;
        self
    }

    /// Registers a callback invoked with the chosen option's `id` when clicked.
    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Returns the index of the currently selected option, if present.
    pub fn selected_index(&self) -> Option<usize> {
        selected_option_index(&self.options, self.selected_id.as_ref())
    }
}

/// Pure helper returning the index of `selected_id` within `options`.
pub fn selected_option_index(options: &[SegmentOption], selected_id: &str) -> Option<usize> {
    options
        .iter()
        .position(|opt| opt.id.as_ref() == selected_id)
}

impl RenderOnce for SegmentedControl {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let track_radius = if self.pill {
            theme.tokens.radii.pill
        } else {
            theme.tokens.radii.md
        };
        let item_radius = if self.pill {
            theme.tokens.radii.pill
        } else {
            theme.tokens.radii.sm
        };

        let hover_bg = to_gpui_hsla(c.hover);
        let mut track = div()
            .id(self.id)
            .p(px(2.0))
            .rounded(px(track_radius))
            .bg(to_gpui_hsla(c.surface))
            .border_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .items_center()
            .gap(px(2.0));

        for (idx, option) in self.options.into_iter().enumerate() {
            let active = option.id == self.selected_id;
            let opt_id = option.id.clone();
            let seg_element_id = SharedString::from(format!("segment-{idx}-{}", option.id));

            let mut seg = div()
                .id(seg_element_id)
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(item_radius))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .text_size(px(theme.tokens.typography.meta))
                .cursor_pointer()
                .child(option.label);

            if active {
                seg = seg
                    .bg(to_gpui_hsla(c.elevated))
                    .border_1()
                    .border_color(to_gpui_hsla(c.border_strong))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.ink));
            } else {
                seg = seg
                    .border_1()
                    .border_color(to_gpui_hsla(orbyn_native_theme::RgbaColor::from_hex_alpha(
                        0x00_00_00, 0.0,
                    )))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .hover(move |style| style.bg(hover_bg));
            }

            if let Some(on_select) = self.on_select.as_ref().map(Rc::clone) {
                seg = seg.on_click(move |_event, window, cx| {
                    on_select(&opt_id, window, cx);
                });
            }

            track = track.child(seg);
        }

        track
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_option_index_finds_active_segment() {
        let options = vec![
            SegmentOption::new("light", "Light"),
            SegmentOption::new("dark", "Dark"),
            SegmentOption::new("dim", "Dim"),
        ];
        assert_eq!(selected_option_index(&options, "light"), Some(0));
        assert_eq!(selected_option_index(&options, "dim"), Some(2));
        assert_eq!(selected_option_index(&options, "missing"), None);
    }
}
