//! ADE ↔ IDE mode state, file-open requests and selection handoffs.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Which workbench surface is active.
pub enum IdeMode {
    Ade,
    Ide,
}
}

wire_enum! {
/// Whether the ADE thread panel is docked beside the IDE or hidden.
pub enum IdeDockState {
    Hidden,
    Docked,
}
}

wire! {
/// A file location opened or focused in the IDE.
pub struct IdeFileLocation {
    pub path: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub column: Option<u32>,
}
}

wire! {
/// Current IDE shell availability, active surface mode and workspace focus.
pub struct IdeStatus {
    pub available: bool,
    pub mode: IdeMode,
    pub dock: IdeDockState,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub active_file: Option<IdeFileLocation>,
    #[serde(default)]
    pub reason: Option<String>,
}
}

wire! {
/// Request to switch between ADE and IDE mode and optionally update the ADE dock state.
pub struct SetIdeMode {
    pub mode: IdeMode,
    #[serde(default)]
    pub dock: Option<IdeDockState>,
}
}

wire! {
/// Request to open a file location in the IDE shell.
pub struct IdeOpenFileRequest {
    #[serde(default)]
    pub project_id: Option<String>,
    pub path: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub column: Option<u32>,
    #[serde(default)]
    pub switch_to_ide: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_path: Option<String>,
}
}

wire! {
/// A code selection or diagnostic handed off from the IDE to an ADE thread.
pub struct IdeSelectionHandoff {
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    pub path: String,
    pub line: u32,
    #[serde(default)]
    pub end_line: Option<u32>,
    #[serde(default)]
    pub excerpt: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub diagnostic: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
}
}
