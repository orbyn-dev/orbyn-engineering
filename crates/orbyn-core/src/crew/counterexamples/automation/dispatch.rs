//! Delegation bindings and task receipts shared by repair and verification.

use orbyn_contracts::{PermissionMode, Thread};

use crate::error::{CoreError, Result};
use crate::governance::approvals::RunScope;
use crate::tools::mcp::McpBinding;

pub(super) fn auto_binding(thread: &Thread, run_id: String) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id,
            thread_id: thread.id.clone(),
            project_id: thread.project_id.clone(),
            engine: thread.engine.clone(),
            family: thread.engine.clone(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

pub(super) fn task_id_of(dispatched: &serde_json::Value) -> Result<String> {
    dispatched
        .get("task_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| CoreError::Internal("the repair task was not queued".into()))
}
