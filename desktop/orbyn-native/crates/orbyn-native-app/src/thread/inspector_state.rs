//! Pure layout, tab, mode, resize, and collapse-spring state for [`super::inspector::InspectorShell`].

use orbyn_native_ui::{SplitterState, SpringPreset, SpringTrack};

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

    /// Stable identifier used by `SegmentedControl`.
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

    /// Stable identifier used by `SegmentedControl`.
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
