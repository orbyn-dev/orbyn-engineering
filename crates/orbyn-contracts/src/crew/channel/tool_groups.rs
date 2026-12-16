//! Trusted Explain tool-call groups: recorded Code Mode runs joined to their parent tool call.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// One child call of a recorded Code Mode run.
pub struct ToolCallGroupChild {
    /// Service-minted stable identity: `code-run:<run_id>:<index>`.
    pub tool_call_id: String,
    pub index: u32,
    pub tool: String,
    /// The recorded call status: `running`, `ok`, `failed` or `denied`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable, type = "number")]
    pub duration_ms: Option<u64>,
}
}

wire! {
/// One trusted Code Mode parent group: a recorded run matched to the engine's parent tool call.
pub struct ToolCallGroup {
    /// The engine's tool-call id for the parent `orbyn_code_run` call.
    pub parent_tool_call_id: String,
    /// The engine's recorded name for that call (for example `mcp__orbyn_engineering__orbyn_code_run`).
    pub parent_tool_name: String,
    /// Safe display label for the parent: `Code Mode run`.
    pub parent_description: String,
    pub run_id: String,
    /// True for groups returned here; unmatched records are omitted rather than guessed.
    pub trusted: bool,
    pub child_count: u32,
    pub children: Vec<ToolCallGroupChild>,
}
}

wire! {
/// `GET /api/crew/threads/{id}/tool-groups`: trusted Code Mode parent groups for one thread.
pub struct ThreadToolGroups {
    pub thread_id: String,
    pub groups: Vec<ToolCallGroup>,
}
}
