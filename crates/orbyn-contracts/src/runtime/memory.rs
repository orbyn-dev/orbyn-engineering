//! Persistent memory entries shared by the daemon and the web UI:
//! project-scoped and personal lessons remembered across sessions,
//! pending agent suggestions ("Needs you") and approved or stale entries.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Whether a memory belongs to one project or across all projects on this device.
pub enum MemoryScope {
    Project,
    Personal,
}
}

wire_enum! {
/// Review state of a memory entry.
pub enum MemoryStatus {
    Pending,
    Approved,
    Stale,
}
}

wire! {
/// One stored memory entry.
pub struct MemoryEntry {
    pub id: String,
    pub title: String,
    pub lesson: String,
    pub why: String,
    pub scope: MemoryScope,
    pub project_id: Option<String>,
    pub saved_by: String,
    pub status: MemoryStatus,
    pub created_at: String,
    pub updated_at: String,
    pub checked_at: Option<String>,
}
}

wire! {
/// `GET /api/memory` response.
pub struct MemoryList {
    pub entries: Vec<MemoryEntry>,
    pub pending_count: u32,
    pub total_count: u32,
    pub mcp_running: bool,
}
}

wire! {
/// `POST /api/memory` body.
#[serde(deny_unknown_fields)]
pub struct CreateMemoryInput {
    pub title: String,
    pub lesson: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub why: Option<String>,
    pub scope: MemoryScope,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub project_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub saved_by: Option<String>,
}
}

wire! {
/// `PATCH /api/memory/{id}` body.
#[serde(deny_unknown_fields)]
pub struct UpdateMemoryInput {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub title: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lesson: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub why: Option<String>,
}
}
