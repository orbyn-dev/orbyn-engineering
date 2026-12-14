//! Phase 1 stub: GPU-accelerated Markdown & syntax-highlighted code block renderer.

/// Placeholder document model for Phase 1 Markdown rendering.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MarkdownDocument {
    pub source: String,
}

impl MarkdownDocument {
    /// Wraps raw Markdown text for Phase 1 parsing and rendering.
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
        }
    }
}
