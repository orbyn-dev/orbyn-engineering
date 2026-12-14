//! Pure-Rust GPUI-free view models and reactive reducers for sidebar, thread canvas,
//! composer, tray popover, and workspace-confined file reference links.

pub mod canvas;
pub mod composer;
pub mod links;
pub mod sidebar;
pub mod tray;

pub use canvas::{
    CanvasMessage, CanvasToolCall, CanvasTurnRole, CrewHandoffArc, InlineApprovalCard,
    InlineApprovalKind, ThreadCanvasState,
};
pub use composer::{AttachmentUploadState, ComposerState, DraftAttachment};
pub use links::{FileRefKind, FileReference, parse_file_references, resolve_file_target};
pub use sidebar::{SidebarFilter, SidebarProjectGroup, SidebarState, SidebarThreadItem};
pub use tray::{PlanUsageSummary, TraySummaryState, TrayThreadRow, TrayThreadStatus};
