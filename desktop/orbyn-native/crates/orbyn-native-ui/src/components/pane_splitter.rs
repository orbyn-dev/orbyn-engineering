//! Native GPUI draggable pane splitter with 5px hit target, hairline, and grab pill.

use std::rc::Rc;

use gpui::{
    App, AppContext, Context, DragMoveEvent, ElementId, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Render, RenderOnce,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::read_theme_or_default;
use crate::theme_context::{semantic_tints, to_gpui_hsla};

/// Keyboard resize step in logical pixels (normal arrow key).
pub const KEYBOARD_STEP_PX: f32 = 16.0;
/// Keyboard resize step in logical pixels when holding Shift.
pub const KEYBOARD_LARGE_STEP_PX: f32 = 48.0;

/// Orientation of a resizable pane divider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitAxis {
    /// Vertical divider separating left and right panes (resized horizontally).
    #[default]
    Vertical,
    /// Horizontal divider separating top and bottom panes (resized vertically).
    Horizontal,
}

/// Drag payload emitted by [`PaneSplitter`] so drag moves track cleanly outside the 5px hitbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitterDrag {
    pub id: ElementId,
    pub axis: SplitAxis,
}

struct EmptyDragGhost;

impl Render for EmptyDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_0()
    }
}

/// Pure resize state for a clamped pane splitter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitterState {
    pub size_px: f32,
    pub min_px: f32,
    pub max_px: f32,
    pub dragging: bool,
}

impl SplitterState {
    /// Creates a new [`SplitterState`] with finite bounds and `size_px` clamped to `[min_px, max_px]`.
    pub fn new(size_px: f32, min_px: f32, max_px: f32) -> Self {
        let min_clean = if min_px.is_finite() {
            min_px.max(0.0)
        } else {
            0.0
        };
        let max_clean = if max_px.is_finite() {
            max_px.max(0.0)
        } else {
            min_clean
        };
        let (lo, hi) = if min_clean <= max_clean {
            (min_clean, max_clean)
        } else {
            (max_clean, min_clean)
        };
        let size_clean = if size_px.is_finite() { size_px } else { lo };
        Self {
            size_px: size_clean.clamp(lo, hi),
            min_px: lo,
            max_px: hi,
            dragging: false,
        }
    }

    /// Applies a pointer delta in logical pixels, clamping to `[min_px, max_px]`.
    pub fn apply_delta(&mut self, delta: f32) -> f32 {
        if delta.is_finite() {
            self.size_px = (self.size_px + delta).clamp(self.min_px, self.max_px);
        }
        self.size_px
    }

    /// Applies keyboard resize steps (`16px` per step, or `48px` when `large` / Shift is held).
    pub fn apply_keyboard_step(&mut self, steps: i32, large: bool) -> f32 {
        let unit = if large {
            KEYBOARD_LARGE_STEP_PX
        } else {
            KEYBOARD_STEP_PX
        };
        self.apply_delta(steps as f32 * unit)
    }
}

type MouseDownHandler = Rc<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;
type DragDeltaHandler = Rc<dyn Fn(f32, &MouseMoveEvent, &mut Window, &mut App) + 'static>;

/// Draggable pane splitter with a `5px` hit target, `1px` resting hairline, and a
/// `2px` accent rail + centered `32×3px` grab pill when hovered or actively dragging.
#[derive(IntoElement)]
pub struct PaneSplitter {
    id: ElementId,
    axis: SplitAxis,
    dragging: bool,
    hovered: bool,
    drag_origin_px: Option<f32>,
    on_mouse_down: Option<MouseDownHandler>,
    on_drag_delta: Option<DragDeltaHandler>,
}

impl PaneSplitter {
    /// Creates a new [`PaneSplitter`] along `axis`.
    pub fn new(id: impl Into<ElementId>, axis: SplitAxis) -> Self {
        Self {
            id: id.into(),
            axis,
            dragging: false,
            hovered: false,
            drag_origin_px: None,
            on_mouse_down: None,
            on_drag_delta: None,
        }
    }

    /// Marks the splitter as currently being dragged.
    pub fn dragging(mut self, dragging: bool) -> Self {
        self.dragging = dragging;
        self
    }

    /// Marks the splitter as hovered (e.g. from external hover tracking).
    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    /// Optional reference coordinate along the resize axis used to compute delta on drag move.
    pub fn drag_origin_px(mut self, origin_px: f32) -> Self {
        if origin_px.is_finite() {
            self.drag_origin_px = Some(origin_px);
        }
        self
    }

    /// Registers a callback invoked on primary mouse button down.
    pub fn on_mouse_down(
        mut self,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_mouse_down = Some(Rc::new(handler));
        self
    }

    /// Registers a callback invoked with the pointer delta along the resize axis during drag.
    pub fn on_drag_delta(
        mut self,
        handler: impl Fn(f32, &MouseMoveEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_drag_delta = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PaneSplitter {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let c = theme.tokens.colors;
        let tints = semantic_tints(theme.mode);
        let active = self.dragging || self.hovered;
        let line_color = if active {
            tints.accent
        } else {
            to_gpui_hsla(c.border)
        };
        let line_thickness = if active { 2.0 } else { 1.0 };
        let splitter_id = self.id.clone();

        let mut handle = match self.axis {
            SplitAxis::Vertical => div()
                .id(self.id)
                .w(px(5.0))
                .h_full()
                .flex_shrink_0()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .cursor_col_resize()
                .child(div().w(px(line_thickness)).h_full().bg(line_color)),
            SplitAxis::Horizontal => div()
                .id(self.id)
                .h(px(5.0))
                .w_full()
                .flex_shrink_0()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .cursor_row_resize()
                .child(div().h(px(line_thickness)).w_full().bg(line_color)),
        };

        if active {
            let pill = match self.axis {
                SplitAxis::Vertical => div()
                    .absolute()
                    .w(px(3.0))
                    .h(px(32.0))
                    .rounded(px(999.0))
                    .bg(tints.accent),
                SplitAxis::Horizontal => div()
                    .absolute()
                    .w(px(32.0))
                    .h(px(3.0))
                    .rounded(px(999.0))
                    .bg(tints.accent),
            };
            handle = handle.child(pill);
        } else {
            let hover_tint = tints.accent_bg;
            handle = handle.hover(move |style| style.bg(hover_tint));
        }

        if let Some(on_mouse_down) = self.on_mouse_down {
            handle = handle.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(event, window, cx);
            });
        }

        let drag_payload = SplitterDrag {
            id: splitter_id.clone(),
            axis: self.axis,
        };
        handle = handle.on_drag(drag_payload, |_drag, _offset, _window, cx| {
            cx.new(|_| EmptyDragGhost)
        });

        if let Some(on_drag_delta) = self.on_drag_delta {
            let axis = self.axis;
            let origin = self.drag_origin_px;
            handle = handle.on_drag_move(
                move |drag_event: &DragMoveEvent<SplitterDrag>, window, cx| {
                    if drag_event.drag(cx).id != splitter_id {
                        return;
                    }
                    let pos = match axis {
                        SplitAxis::Vertical => f32::from(drag_event.event.position.x),
                        SplitAxis::Horizontal => f32::from(drag_event.event.position.y),
                    };
                    let center = match axis {
                        SplitAxis::Vertical => f32::from(drag_event.bounds.center().x),
                        SplitAxis::Horizontal => f32::from(drag_event.bounds.center().y),
                    };
                    let delta = origin.map_or(pos - center, |start| pos - start);
                    on_drag_delta(delta, &drag_event.event, window, cx);
                },
            );
        }

        handle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitter_state_clamps_deltas_and_guards_non_finite_inputs() {
        let mut state = SplitterState::new(260.0, 180.0, 480.0);
        assert_eq!(state.size_px, 260.0);
        assert_eq!(state.apply_delta(40.0), 300.0);
        assert_eq!(state.apply_delta(500.0), 480.0);
        assert_eq!(state.apply_delta(-900.0), 180.0);
        assert_eq!(state.apply_delta(f32::NAN), 180.0);

        let sanitized = SplitterState::new(f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
        assert_eq!(sanitized.min_px, 0.0);
        assert_eq!(sanitized.max_px, 0.0);
        assert_eq!(sanitized.size_px, 0.0);
    }

    #[test]
    fn splitter_state_keyboard_steps_use_16px_and_48px_shift() {
        let mut state = SplitterState::new(240.0, 160.0, 400.0);
        assert_eq!(state.apply_keyboard_step(1, false), 256.0);
        assert_eq!(state.apply_keyboard_step(-2, false), 224.0);
        assert_eq!(state.apply_keyboard_step(1, true), 272.0);
        assert_eq!(state.apply_keyboard_step(10, true), 400.0);
        assert_eq!(state.apply_keyboard_step(-10, true), 160.0);
    }
}
