//! Isolated worker workspace lease contract shared by live channel events and session views.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Execution surface mode of an isolated worker workspace lease.
pub enum SessionWorkspaceMode {
    Code,
    Browser,
    GuestDesktop,
    Personal,
}
}

wire! {
/// Lease identifying the isolated workspace bound to a worker or delegated bot session.
pub struct SessionWorkspaceLease {
    pub workspace_id: String,
    pub mode: SessionWorkspaceMode,
    #[ts(type = "number")]
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub checkout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview_tab_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub policy_revision: Option<String>,
}
}
