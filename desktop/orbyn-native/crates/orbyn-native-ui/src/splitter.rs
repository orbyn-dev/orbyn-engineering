//! Phase 1 stub: draggable multi-pane splitter layout primitive.

/// Orientation of a resizable pane divider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

/// Placeholder state for Phase 1 `PaneSplitter`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitterState {
    pub axis: SplitAxis,
    pub ratio: f32,
    pub min_leading_px: f32,
}

impl SplitterState {
    /// Creates a splitter clamped to `[0.1, 0.9]`.
    pub fn new(axis: SplitAxis, ratio: f32, min_leading_px: f32) -> Self {
        Self {
            axis,
            ratio: ratio.clamp(0.1, 0.9),
            min_leading_px,
        }
    }
}
