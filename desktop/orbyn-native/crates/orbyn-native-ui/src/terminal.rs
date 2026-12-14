//! Phase 1 stub: native GPU terminal grid & PTY viewport.

/// Placeholder terminal grid dimensions for Phase 1 PTY rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalViewport {
    pub cols: u16,
    pub rows: u16,
}

impl Default for TerminalViewport {
    fn default() -> Self {
        Self {
            cols: 100,
            rows: 32,
        }
    }
}
