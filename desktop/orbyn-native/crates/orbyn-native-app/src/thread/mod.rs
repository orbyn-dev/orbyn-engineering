//! Core GPUI workspace views: sidebar, streaming thread canvas, multi-provider composer, and
//! collapsible right inspector shell (Phase 2B).

pub mod canvas;
pub mod composer;
pub mod inspector;
pub mod sidebar;

pub use canvas::{
    ApprovalCard, ApprovalState, AttachmentPill, MessageBlock, MessageRole, OpenFileTarget,
    ThreadCanvas, ThreadMessage, extract_file_targets, parse_safe_file_target,
};
pub use composer::{
    ComposerAttachment, ComposerState, EffortLevel, ModelOption, MultiProviderComposer,
    default_multi_provider_catalog,
};
pub use inspector::{
    INSPECTOR_DEFAULT_WIDTH_PX, INSPECTOR_MAX_WIDTH_PX, INSPECTOR_MIN_WIDTH_PX, InspectorShell,
    InspectorState, InspectorTab, WorkspaceMode,
};
pub use sidebar::{
    ProjectGroup, SIDEBAR_WIDTH_PX, SidebarNavItem, SidebarState, SidebarThreadItem, SidebarView,
    ThreadFilter, ThreadStatus,
};
