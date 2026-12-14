//! 380px collapsible Right Inspector Shell with spring collapse and clamped drag resize.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px, svg,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};
use orbyn_native_ui::{
    OrbynThemeContext, PaneSplitter, SplitAxis, SplitterState, SpringPreset, SpringTrack,
    semantic_tints, to_gpui_hsla,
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

/// Optional summary stats displayed at the top of the `Changes` tab (`+N -M`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffSummary {
    pub files: usize,
    pub additions: usize,
    pub deletions: usize,
}

/// Collapsible, resizable right inspector floating card with `Changes | Memory | Plan`
/// tab strip, optional diff summary row, and child body slot.
#[derive(IntoElement)]
pub struct InspectorShell {
    state: InspectorState,
    #[allow(dead_code)]
    on_mode_change: Option<ModeChangeHandler>,
    on_tab_change: Option<TabChangeHandler>,
    on_toggle: Option<ToggleHandler>,
    on_resize_delta: Option<ResizeDeltaHandler>,
    diff_summary: Option<DiffSummary>,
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
            diff_summary: None,
            children: Vec::new(),
        }
    }

    /// Kept for backwards compatibility with callers; mode switching lives in the titlebar.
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

    /// Displays a green/red `+N -M` diff summary row at the top of the `Changes` tab.
    pub fn diff_summary(mut self, files: usize, additions: usize, deletions: usize) -> Self {
        self.diff_summary = Some(DiffSummary {
            files,
            additions,
            deletions,
        });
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

fn inspector_card_colors(mode: ThemeMode) -> (Hsla, Hsla) {
    match mode {
        ThemeMode::Light => (
            to_gpui_hsla(RgbaColor::from_hex(0xfa_fa_fa)),
            to_gpui_hsla(RgbaColor::from_rgb_alpha(0, 0, 0, 0.065)),
        ),
        ThemeMode::Dark => (
            to_gpui_hsla(RgbaColor::from_hex(0x11_11_13)),
            to_gpui_hsla(RgbaColor::from_rgb_alpha(255, 255, 255, 0.08)),
        ),
        ThemeMode::Dim => (
            to_gpui_hsla(RgbaColor::from_hex(0x1a_1d_24)),
            to_gpui_hsla(RgbaColor::from_rgb_alpha(255, 255, 255, 0.08)),
        ),
    }
}

/// Renders a compact green/red `+N -M` diff summary badge row for the `Changes` tab.
pub fn render_diff_summary_row(summary: DiffSummary, theme: &OrbynThemeContext) -> Div {
    let c = theme.tokens.colors;
    let tints = semantic_tints(theme.mode);
    let file_label = if summary.files == 1 {
        "1 file changed".to_owned()
    } else {
        format!("{} files changed", summary.files)
    };
    let add_badge = div()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(999.0))
        .bg(tints.green_bg)
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tints.green)
        .child(format!("+{}", summary.additions));
    let del_badge = div()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(999.0))
        .bg(tints.red_bg)
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tints.red)
        .child(format!("-{}", summary.deletions));

    div()
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(to_gpui_hsla(c.surfaces.raise))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(to_gpui_hsla(c.ink_muted))
                .child(file_label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(add_badge)
                .child(del_badge),
        )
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

        let (card_bg, card_border) = inspector_card_colors(theme.mode);
        let (hover, active_bg) = (to_gpui_hsla(c.hover), to_gpui_hsla(c.active));
        let (ink, muted) = (to_gpui_hsla(c.ink), to_gpui_hsla(c.ink_muted));

        let mut tab_strip = div()
            .id("inspector-tab-strip")
            .flex()
            .items_center()
            .gap(px(2.0));
        for tab in InspectorTab::ALL {
            let active = tab == self.state.tab;
            let id = SharedString::from(format!("inspector-tab-{}", tab.id()));
            let mut btn = div()
                .id(id)
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(7.0))
                .flex()
                .items_center()
                .text_size(px(12.0))
                .cursor_pointer()
                .child(tab.label());
            btn = if active {
                btn.bg(active_bg)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink)
            } else {
                btn.text_color(muted).hover(move |s| s.bg(hover))
            };
            if let Some(handler) = self.on_tab_change.as_ref().map(Rc::clone) {
                btn = btn.on_click(move |_ev, window, cx| handler(tab, window, cx));
            }
            tab_strip = tab_strip.child(btn);
        }

        let on_toggle_cb = self.on_toggle;
        let local_for_close = local_entity;
        let reduce_motion = theme.reduce_motion;
        let close_btn = div()
            .id("inspector-close")
            .size(px(26.0))
            .flex_shrink_0()
            .rounded(px(7.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(
                svg()
                    .path("icons/x.svg")
                    .size(px(14.0))
                    .flex_shrink_0()
                    .text_color(muted),
            )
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

        let header = div()
            .w_full()
            .h(px(42.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(card_border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(tab_strip)
            .child(close_btn);

        let mut body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0));
        if self.state.tab == InspectorTab::Changes
            && let Some(summary) = self.diff_summary
        {
            body = body.child(render_diff_summary_row(summary, &theme));
        }
        for child in self.children {
            body = body.child(child);
        }

        let card = div()
            .id("inspector-panel")
            .flex_1()
            .min_h_0()
            .my(px(8.0))
            .mr(px(8.0))
            .rounded(px(14.0))
            .overflow_hidden()
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .flex()
            .flex_col()
            .child(header)
            .child(body);

        let panel_slot = div()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(card);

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
            .child(panel_slot)
    }
}
