//! Phase 1 stub: native Orbyn buttons, pills, inputs, and segmented controls.

/// Visual emphasis variant for Orbyn Native buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    #[default]
    Secondary,
    Primary,
    Ghost,
    Danger,
}

/// Placeholder descriptor for Phase 1 `ControlSpec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlSpec {
    pub label: String,
    pub variant: ButtonVariant,
    pub disabled: bool,
}
