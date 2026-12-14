//! 380px collapsible Right Inspector Shell with spring collapse and clamped drag resize.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Entity, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement, RenderOnce, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, PaneSplitter, SegmentOption,
    SegmentedControl, SplitAxis, SplitterState, SpringPreset, SpringTrack, to_gpui_hsla,
};

pub use crate::thread::inspector_state::{
    INSPECTOR_DEFAULT_WIDTH_PX, INSPECTOR_MAX_WIDTH_PX, INSPECTOR_MIN_WIDTH_PX, InspectorState,
    InspectorTab, WorkspaceMode,
};

type ModeChangeHandler = Rc<dyn Fn(WorkspaceMode, &mut Window, &mut App) + 'static>;
type TabChangeHandler = Rc<dyn Fn(InspectorTab, &mut Window, &mut App) + 'static>;
type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App) + 'static>;
type ResizeDeltaHandler = Rc<dyn Fn(f32, &MouseMoveEvent, &mut Window, &mut App) + 'static>;

struct InspectorLocalState {
    last_props_open: bool,
    last_props_width_px: f32,
    last_props_spring_value: f32,
    width_px: f32,
    anim_spring: SpringTrack,
    anim_scheduled: bool,
    last_tick: Option<Instant>,
    dragging: bool,
    drag_origin_px: Option<f32>,
}

impl InspectorLocalState {
    fn from_props(props: &InspectorState) -> Self {
        let initial = if props.open { 1.0 } else { 0.0 };
        Self {
            last_props_open: props.open,
            last_props_width_px: props.splitter.size_px,
            last_props_spring_value: props.collapse_spring.value,
            width_px: props.splitter.size_px,
            anim_spring: SpringTrack::new(initial, SpringPreset::Drawer),
            anim_scheduled: false,
            last_tick: None,
            dragging: false,
            drag_origin_px: None,
        }
    }

    fn sync_from_props(&mut self, props: &InspectorState, reduce_motion: bool) {
        if (props.splitter.size_px - self.last_props_width_px).abs() > 0.01 {
            self.width_px = props.splitter.size_px;
            self.last_props_width_px = props.splitter.size_px;
        }
        if (props.collapse_spring.value - self.last_props_spring_value).abs() > 0.001 {
            self.anim_spring.snap(props.collapse_spring.value);
            self.last_props_spring_value = props.collapse_spring.value;
            self.last_props_open = props.open;
        } else if props.open != self.last_props_open {
            self.last_props_open = props.open;
            let target = if props.open { 1.0 } else { 0.0 };
            if reduce_motion {
                self.anim_spring.snap(target);
            } else {
                self.anim_spring.set_target(target);
                self.last_tick = Some(Instant::now());
            }
        }
        if reduce_motion && !self.anim_spring.is_settled() {
            let target = if self.last_props_open { 1.0 } else { 0.0 };
            self.anim_spring.snap(target);
        }
    }

    fn effective_width_px(&self, props: &InspectorState) -> f32 {
        if !props.open && (props.collapse_spring.is_settled() || self.anim_spring.is_settled()) {
            return 0.0;
        }
        (self.width_px * self.anim_spring.value.clamp(0.0, 1.0)).max(0.0)
    }

    fn end_drag(entity: &Entity<Self>, cx: &mut App) {
        entity.update(cx, |local, cx| {
            if local.dragging || local.drag_origin_px.is_some() {
                local.dragging = false;
                local.drag_origin_px = None;
                cx.notify();
            }
        });
    }
}

/// Collapsible, resizable right inspector shell with `ADE | IDE` mode toggle,
/// `Changes | Memory | Plan` tab strip, and child body slot.
#[derive(IntoElement)]
pub struct InspectorShell {
    state: InspectorState,
    on_mode_change: Option<ModeChangeHandler>,
    on_tab_change: Option<TabChangeHandler>,
    on_toggle: Option<ToggleHandler>,
    on_resize_delta: Option<ResizeDeltaHandler>,
    children: Vec<AnyElement>,
}

impl InspectorShell {
    /// Creates a new [`InspectorShell`] driven by `state`.
    pub fn new(state: InspectorState) -> Self {
        Self {
            state,
            on_mode_change: None,
            on_tab_change: None,
            on_toggle: None,
            on_resize_delta: None,
            children: Vec::new(),
        }
    }

    /// Registers a callback invoked when the `ADE | IDE` segmented control changes.
    pub fn on_mode_change(
        mut self,
        handler: impl Fn(WorkspaceMode, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_mode_change = Some(Rc::new(handler));
        self
    }

    /// Registers a callback invoked when the `Changes | Memory | Plan` tab changes.
    pub fn on_tab_change(
        mut self,
        handler: impl Fn(InspectorTab, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_tab_change = Some(Rc::new(handler));
        self
    }

    /// Registers a callback invoked when the inspector close/toggle button is clicked.
    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// Registers a callback invoked with signed width deltas from the left [`PaneSplitter`]
    /// (dragging left emits a positive delta to widen the right inspector, matching
    /// [`InspectorState::apply_resize_delta`]).
    pub fn on_resize_delta(
        mut self,
        handler: impl Fn(f32, &MouseMoveEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_resize_delta = Some(Rc::new(handler));
        self
    }

    /// Appends a single child element into the inspector body slot.
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    /// Appends multiple child elements into the inspector body slot.
    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children
            .extend(children.into_iter().map(IntoElement::into_any_element));
        self
    }
}

impl RenderOnce for InspectorShell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Dark));
        let c = theme.tokens.colors;
        let props_state = self.state;

        let local_entity = window.use_keyed_state("inspector-shell-local", cx, |_, _| {
            InspectorLocalState::from_props(&props_state)
        });
        let (width, dragging, drag_origin, should_schedule) =
            local_entity.update(cx, |local, _| {
                local.sync_from_props(&props_state, theme.reduce_motion);
                let schedule = !local.anim_spring.is_settled() && !local.anim_scheduled;
                if schedule {
                    local.anim_scheduled = true;
                }
                (
                    local.effective_width_px(&props_state),
                    local.dragging,
                    local.drag_origin_px,
                    schedule,
                )
            });

        if should_schedule {
            let weak = local_entity.downgrade();
            window.on_next_frame(move |_window, cx| {
                let _ = weak.update(cx, |local, cx| {
                    local.anim_scheduled = false;
                    let now = Instant::now();
                    let dt = local
                        .last_tick
                        .map(|prev| (now - prev).as_secs_f32().clamp(1.0 / 240.0, 1.0 / 20.0))
                        .unwrap_or(1.0 / 60.0);
                    local.last_tick = Some(now);
                    local.anim_spring.step(dt, false);
                    cx.notify();
                });
            });
        }

        if width <= 0.5 {
            return div()
                .id("inspector-collapsed")
                .w(px(0.0))
                .h_full()
                .flex_shrink_0()
                .overflow_hidden();
        }

        let local_for_down = local_entity.clone();
        let local_for_drag = local_entity.clone();
        let local_for_up = local_entity.clone();
        let local_for_up_out = local_entity.clone();
        let on_resize_delta = self.on_resize_delta;

        let mut splitter = PaneSplitter::new("inspector-splitter", SplitAxis::Vertical)
            .dragging(dragging || self.state.splitter.dragging)
            .on_mouse_down(move |event, _window, cx| {
                let origin_x = f32::from(event.position.x);
                local_for_down.update(cx, |local, cx| {
                    local.dragging = true;
                    local.drag_origin_px = Some(origin_x);
                    cx.notify();
                });
            })
            .on_drag_delta(move |delta, event, window, cx| {
                // Left-edge splitter on a right-hand pane: dragging left (negative screen delta)
                // widens the inspector, matching `InspectorState::apply_resize_delta`.
                let signed_delta = -delta;
                let new_x = f32::from(event.position.x);
                local_for_drag.update(cx, |local, cx| {
                    let mut st = SplitterState::new(
                        local.width_px,
                        INSPECTOR_MIN_WIDTH_PX,
                        INSPECTOR_MAX_WIDTH_PX,
                    );
                    local.width_px = st.apply_delta(signed_delta);
                    local.drag_origin_px = Some(new_x);
                    cx.notify();
                });
                if let Some(handler) = on_resize_delta.as_ref() {
                    handler(signed_delta, event, window, cx);
                }
            });
        if let Some(origin) = drag_origin {
            splitter = splitter.drag_origin_px(origin);
        }

        let mode_options: Vec<SegmentOption> = WorkspaceMode::ALL
            .into_iter()
            .map(|m| SegmentOption::new(m.id(), m.label()))
            .collect();
        let mut mode_control =
            SegmentedControl::new("inspector-mode-toggle", mode_options, self.state.mode.id());
        if let Some(handler) = self.on_mode_change {
            mode_control = mode_control.on_select(move |id, window, cx| {
                if let Some(mode) = WorkspaceMode::from_id(id.as_ref()) {
                    handler(mode, window, cx);
                }
            });
        }

        let on_toggle_cb = self.on_toggle;
        let local_for_close = local_entity;
        let reduce_motion = theme.reduce_motion;
        let close_btn = OrbynButton::new("inspector-close", "×")
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Sm)
            .on_click(move |_event, window, cx| {
                cx.stop_propagation();
                local_for_close.update(cx, |local, cx| {
                    if reduce_motion {
                        local.anim_spring.snap(0.0);
                    } else {
                        local.anim_spring.set_target(0.0);
                        local.last_tick = Some(Instant::now());
                    }
                    cx.notify();
                });
                if let Some(handler) = on_toggle_cb.as_ref() {
                    handler(false, window, cx);
                }
            });

        let tab_options: Vec<SegmentOption> = InspectorTab::ALL
            .into_iter()
            .map(|t| SegmentOption::new(t.id(), t.label()))
            .collect();
        let mut tab_control =
            SegmentedControl::new("inspector-tab-strip", tab_options, self.state.tab.id());
        if let Some(handler) = self.on_tab_change {
            tab_control = tab_control.on_select(move |id, window, cx| {
                if let Some(tab) = InspectorTab::from_id(id.as_ref()) {
                    handler(tab, window, cx);
                }
            });
        }

        let mut body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0));
        for child in self.children {
            body = body.child(child);
        }

        let panel = div()
            .id("inspector-panel")
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .bg(to_gpui_hsla(c.surface))
            .border_l_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(mode_control)
                    .child(close_btn),
            )
            .child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.border))
                    .child(tab_control),
            )
            .child(body);

        div()
            .id("inspector-shell")
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                InspectorLocalState::end_drag(&local_for_up, cx);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                InspectorLocalState::end_drag(&local_for_up_out, cx);
            })
            .child(splitter)
            .child(panel)
    }
}
