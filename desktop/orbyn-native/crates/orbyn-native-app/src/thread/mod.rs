//! Core GPUI workspace views: sidebar, streaming thread canvas, multi-provider composer, and
//! collapsible right inspector shell (Phase 2B).

pub mod canvas;
pub mod canvas_blocks;
pub mod composer;
pub mod composer_popover;
pub mod composer_state;
pub mod inspector;
pub mod inspector_state;
pub mod sidebar;
#[cfg(test)]
mod tests;

pub use canvas::{
    ApprovalCard, ApprovalState, AttachmentPill, MessageBlock, MessageRole, OpenFileTarget,
    ThreadCanvas, ThreadMessage, extract_file_targets, parse_safe_file_target,
};
pub use composer::{
    ComposerAttachment, ComposerState, DraftChangeHandler, DraftKeyOutcome, EffortLevel,
    ModelOption, MultiProviderComposer, apply_draft_keystroke, default_multi_provider_catalog,
};
pub use composer_popover::{filter_catalog_by_provider, resolve_model_label};
pub use inspector::{
    INSPECTOR_DEFAULT_WIDTH_PX, INSPECTOR_MAX_WIDTH_PX, INSPECTOR_MIN_WIDTH_PX, InspectorShell,
    InspectorState, InspectorTab, WorkspaceMode,
};
pub use sidebar::{
    ProjectGroup, SIDEBAR_WIDTH_PX, SidebarNavItem, SidebarState, SidebarThreadItem, SidebarView,
    ThreadFilter, ThreadStatus,
};
