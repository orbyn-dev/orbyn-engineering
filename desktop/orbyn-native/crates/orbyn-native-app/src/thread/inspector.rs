//! 380px collapsible Right Inspector Shell with spring collapse and clamped drag resize.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseMoveEvent, ParentElement, RenderOnce,
    Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, PaneSplitter, SegmentOption,
    SegmentedControl, SplitAxis, SplitterState, SpringPreset, SpringTrack, to_gpui_hsla,
};

/// Default logical width of the right inspector pane in pixels.
pub const INSPECTOR_DEFAULT_WIDTH_PX: f32 = 380.0;
/// Minimum resizable logical width of the right inspector pane in pixels.
pub const INSPECTOR_MIN_WIDTH_PX: f32 = 280.0;
/// Maximum resizable logical width of the right inspector pane in pixels.
pub const INSPECTOR_MAX_WIDTH_PX: f32 = 640.0;

/// Primary inspector content tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InspectorTab {
    #[default]
    Changes,
    Memory,
    Plan,
}

impl InspectorTab {
    /// All inspector tabs in display order.
    pub const ALL: [Self; 3] = [Self::Changes, Self::Memory, Self::Plan];

    /// Stable identifier used by [`SegmentedControl`].
    pub const fn id(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Memory => "memory",
            Self::Plan => "plan",
        }
    }

    /// Human-readable tab label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Changes => "Changes",
            Self::Memory => "Memory",
            Self::Plan => "Plan",
        }
    }

    /// Resolves an [`InspectorTab`] from its stable identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "changes" => Some(Self::Changes),
            "memory" => Some(Self::Memory),
            "plan" => Some(Self::Plan),
            _ => None,
        }
    }
}

/// Workspace density/mode toggle displayed in the inspector header (`ADE | IDE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WorkspaceMode {
    #[default]
    Ade,
    Ide,
}

impl WorkspaceMode {
    /// All workspace modes in display order.
    pub const ALL: [Self; 2] = [Self::Ade, Self::Ide];

    /// Stable identifier used by [`SegmentedControl`].
    pub const fn id(self) -> &'static str {
        match self {
            Self::Ade => "ade",
            Self::Ide => "ide",
        }
    }

    /// Human-readable segmented control label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ade => "ADE",
            Self::Ide => "IDE",
        }
    }

    /// Resolves a [`WorkspaceMode`] from its stable identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "ade" => Some(Self::Ade),
            "ide" => Some(Self::Ide),
            _ => None,
        }
    }
}

/// Pure layout, tab, mode, resize, and collapse-spring state for the right inspector pane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectorState {
    pub open: bool,
    pub tab: InspectorTab,
    pub mode: WorkspaceMode,
    pub splitter: SplitterState,
    pub collapse_spring: SpringTrack,
}

impl Default for InspectorState {
    fn default() -> Self {
        Self::new(true)
    }
}

impl InspectorState {
    /// Creates a new [`InspectorState`] settled in either the open or collapsed state.
    pub fn new(open: bool) -> Self {
        let initial = if open { 1.0 } else { 0.0 };
        Self {
            open,
            tab: InspectorTab::Changes,
            mode: WorkspaceMode::Ade,
            splitter: SplitterState::new(
                INSPECTOR_DEFAULT_WIDTH_PX,
                INSPECTOR_MIN_WIDTH_PX,
                INSPECTOR_MAX_WIDTH_PX,
            ),
            collapse_spring: SpringTrack::new(initial, SpringPreset::Drawer),
        }
    }

    /// Opens or collapses the inspector, snapping immediately when `reduce_motion` is enabled.
    pub fn set_open(&mut self, open: bool, reduce_motion: bool) {
        self.open = open;
        let target = if open { 1.0 } else { 0.0 };
        if reduce_motion {
            self.collapse_spring.snap(target);
        } else {
            self.collapse_spring.set_target(target);
        }
    }

    /// Toggles the open state and returns the new `open` flag.
    pub fn toggle(&mut self, reduce_motion: bool) -> bool {
        let next = !self.open;
        self.set_open(next, reduce_motion);
        next
    }

    /// Advances the collapse spring by `dt_secs`; returns `true` while still animating.
    pub fn step_animation(&mut self, dt_secs: f32, reduce_motion: bool) -> bool {
        self.collapse_spring.step(dt_secs, reduce_motion)
    }

    /// Computes the rendered width in logical pixels.
    ///
    /// Guarantees strictly `0.0` when collapsed and settled so zero dead gap remains.
    pub fn effective_width_px(&self) -> f32 {
        if !self.open && self.collapse_spring.is_settled() {
            return 0.0;
        }
        (self.splitter.size_px * self.collapse_spring.value.clamp(0.0, 1.0)).max(0.0)
    }

    /// Applies a horizontal resize delta clamped to `[INSPECTOR_MIN_WIDTH_PX, INSPECTOR_MAX_WIDTH_PX]`.
    pub fn apply_resize_delta(&mut self, delta: f32) -> f32 {
        self.splitter.apply_delta(delta)
    }

    /// Switches the active inspector tab.
    pub fn set_tab(&mut self, tab: InspectorTab) {
        self.tab = tab;
    }

    /// Switches the active workspace mode (`ADE` / `IDE`).
    pub fn set_mode(&mut self, mode: WorkspaceMode) {
        self.mode = mode;
    }
}

type ModeChangeHandler = Rc<dyn Fn(WorkspaceMode, &mut Window, &mut App) + 'static>;
type TabChangeHandler = Rc<dyn Fn(InspectorTab, &mut Window, &mut App) + 'static>;
type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App) + 'static>;
type ResizeDeltaHandler = Rc<dyn Fn(f32, &MouseMoveEvent, &mut Window, &mut App) + 'static>;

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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let width = self.state.effective_width_px();
        if width <= 0.5 {
            return div()
                .id("inspector-collapsed")
                .w(px(0.0))
                .h_full()
                .flex_shrink_0()
                .overflow_hidden();
        }

        let theme = cx
            .try_global::<OrbynThemeContext>()
            .cloned()
            .unwrap_or_else(|| OrbynThemeContext::new(ThemeMode::Dark));
        let c = theme.tokens.colors;

        let mut splitter = PaneSplitter::new("inspector-splitter", SplitAxis::Vertical)
            .dragging(self.state.splitter.dragging);
        if let Some(handler) = self.on_resize_delta {
            splitter = splitter.on_drag_delta(move |delta, event, window, cx| {
                // Left-edge splitter on a right-hand pane: dragging left (negative screen delta)
                // widens the inspector, matching `InspectorState::apply_resize_delta`.
                handler(-delta, event, window, cx);
            });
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

        let mut close_btn = OrbynButton::new("inspector-close", "×")
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Sm);
        if let Some(handler) = self.on_toggle {
            close_btn = close_btn.on_click(move |_event, window, cx| {
                handler(false, window, cx);
            });
        }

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
            .child(splitter)
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapse_spring_converges_to_exact_zero_and_target_width() {
        let mut state = InspectorState::new(true);
        assert_eq!(state.effective_width_px(), INSPECTOR_DEFAULT_WIDTH_PX);

        state.set_open(false, false);
        for _ in 0..240 {
            if !state.step_animation(1.0 / 120.0, false) {
                break;
            }
        }
        assert!(state.collapse_spring.is_settled());
        assert_eq!(state.effective_width_px(), 0.0);

        state.set_open(true, false);
        for _ in 0..240 {
            if !state.step_animation(1.0 / 120.0, false) {
                break;
            }
        }
        assert!(state.collapse_spring.is_settled());
        assert_eq!(state.effective_width_px(), INSPECTOR_DEFAULT_WIDTH_PX);
    }

    #[test]
    fn reduce_motion_snaps_immediately_to_zero_and_target_width() {
        let mut state = InspectorState::new(true);
        assert!(!state.toggle(true));
        assert!(state.collapse_spring.is_settled());
        assert_eq!(state.effective_width_px(), 0.0);

        assert!(state.toggle(true));
        assert!(state.collapse_spring.is_settled());
        assert_eq!(state.effective_width_px(), INSPECTOR_DEFAULT_WIDTH_PX);
    }

    #[test]
    fn splitter_resize_clamps_to_min_and_max_bounds() {
        let mut state = InspectorState::default();
        assert_eq!(state.splitter.size_px, INSPECTOR_DEFAULT_WIDTH_PX);

        assert_eq!(state.apply_resize_delta(40.0), 420.0);
        assert_eq!(state.apply_resize_delta(500.0), INSPECTOR_MAX_WIDTH_PX);
        assert_eq!(state.apply_resize_delta(-900.0), INSPECTOR_MIN_WIDTH_PX);
        assert_eq!(state.apply_resize_delta(f32::NAN), INSPECTOR_MIN_WIDTH_PX);
        assert_eq!(state.effective_width_px(), INSPECTOR_MIN_WIDTH_PX);
    }

    #[test]
    fn tab_and_workspace_mode_switching() {
        let mut state = InspectorState::default();
        assert_eq!(state.tab, InspectorTab::Changes);
        assert_eq!(state.mode, WorkspaceMode::Ade);
        assert_eq!(InspectorTab::ALL.len(), 3);
        assert_eq!(WorkspaceMode::ALL.len(), 2);

        state.set_tab(InspectorTab::Memory);
        assert_eq!(state.tab, InspectorTab::Memory);
        assert_eq!(InspectorTab::from_id("plan"), Some(InspectorTab::Plan));
        assert_eq!(InspectorTab::from_id("missing"), None);

        state.set_mode(WorkspaceMode::Ide);
        assert_eq!(state.mode, WorkspaceMode::Ide);
        assert_eq!(WorkspaceMode::Ide.id(), "ide");
        assert_eq!(WorkspaceMode::Ide.label(), "IDE");
        assert_eq!(WorkspaceMode::from_id("ade"), Some(WorkspaceMode::Ade));
        assert_eq!(WorkspaceMode::from_id("missing"), None);
    }
}
