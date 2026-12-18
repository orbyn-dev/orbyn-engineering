//! K9-a Phase 2 tools: the Chief's `crew_restore_context` Crew tool and the worker's allowlisted
//! `crew_context_candidates` / `crew_restore_context` MCP tools.
//!
//! Both reuse the same core candidate/select/cancel paths, caps, digest re-verification, one
//! pending rule, F5 plan routing and apply/audit/injection authentication as the person routes.
//! The Chief tool takes explicit worker + episode + item ids and records actor `chief`; the worker
//! tools act only on the caller's own thread/episode and record actor `worker`. Neither starts or
//! queues a run, and neither ever restores automatically.

use std::sync::Arc;

use orbyn_contracts::{
    CancelContextRestoreRequest, CrewError, ErrorCode, SelectContextRestoreItem,
    SelectContextRestoreRequest,
};
use serde_json::{Map, Value, json};

use super::{ACTOR_CHIEF, ACTOR_WORKER};
use crate::app::Core;
use crate::crew::guard::refuse_secret;
use crate::crew::lifecycle::is_final;
use crate::crew::start::Caller;
use crate::crew::tool::{CONTEXT_CANDIDATES_TOOL, RESTORE_CONTEXT_TOOL, invalid};
use crate::error::CoreError;
use crate::tools::mcp::McpBinding;
use crate::util::new_id;

/// The Chief's Crew tool spec: list candidates, select explicit ids, or cancel a pending one.
pub(crate) fn restore_context_chief_tool_spec() -> Value {
    json!({
        "name": RESTORE_CONTEXT_TOOL,
        "description": "Chief/lead only: restore recorded context once into a worker's next non-bare run. `action: candidates` lists bounded candidates (metadata and redacted previews only) for a worker's latest completed compaction episode (or `episode: compaction:<seq>`). `action: select` queues an explicit selection of recorded item `id` + `source_digest` values (1 to 8; 4 KiB per item; 12 KiB block; over-cap rejected, never trimmed) for that worker; nothing runs automatically and the next non-bare run consumes it once. `action: cancel` cancels a pending selection by `selection_id`. Recorded sources only; secrets are omitted; a changed/missing item becomes unavailable, never substituted; plan items route through F5. Actor is recorded as chief; untrusted projects and workers outside this conversation are refused.",
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "action": { "type": "string", "enum": ["candidates", "select", "cancel"] },
                "worker_thread_id": { "type": "string" },
                "episode": { "type": "string", "description": "compaction:<event seq>; defaults to the worker's latest completed compaction." },
                "selection_id": { "type": "string", "description": "Optional for select (generated when absent); required for cancel." },
                "items": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 8,
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": { "id": { "type": "string" }, "source_digest": { "type": "string" } },
                        "required": ["id", "source_digest"]
                    }
                }
            },
            "required": ["action", "worker_thread_id"]
        }
    })
}

/// The worker's own candidate list tool spec.
pub(crate) fn context_candidates_tool_spec() -> Value {
    json!({
        "name": CONTEXT_CANDIDATES_TOOL,
        "description": "List bounded recorded-context candidates from your own thread's latest completed compaction episode (or a named current `episode: compaction:<seq>`). Metadata and redacted previews only (40 candidates max; secret-bearing items are counted as omitted and never listed; over-cap items are listed as too_large and not selectable). The result names the `episode` and each candidate's `id` and `source_digest`; pass explicit ids and digests to `crew_restore_context`. This lists only; nothing is restored or started.",
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "episode": { "type": "string", "description": "compaction:<event seq>; defaults to your latest completed compaction." }
            }
        }
    })
}

/// The worker's own select tool spec (same name as the Chief tool, own-thread schema).
pub(crate) fn restore_context_worker_tool_spec() -> Value {
    json!({
        "name": RESTORE_CONTEXT_TOOL,
        "description": "Restore your own recorded items once into your next non-bare run. Pass explicit item `id` + `source_digest` values from `crew_context_candidates` (1 to 8 items; 4 KiB per item; 12 KiB block; over-cap rejected, never trimmed). Only your own thread and latest completed compaction episode can be selected; another worker cannot be named or read. The audit records actor worker; secrets are omitted and changed/missing items become unavailable, never substituted; plan items route through F5. Nothing runs automatically, your current turn is not changed, and the next non-bare run consumes the selection once (a bare /compact does not).",
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "episode": { "type": "string", "description": "compaction:<event seq>; defaults to your latest completed compaction." },
                "selection_id": { "type": "string", "description": "Optional idempotency key; generated when absent." },
                "items": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 8,
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": { "id": { "type": "string" }, "source_digest": { "type": "string" } },
                        "required": ["id", "source_digest"]
                    }
                }
            },
            "required": ["items"]
        }
    })
}

fn arguments<'a>(args: &'a Value, tool: &str) -> Result<&'a Map<String, Value>, CrewError> {
    args.as_object()
        .ok_or_else(|| invalid(format!("{tool}: arguments must be an object")))
}

fn reject_unknown(
    fields: &Map<String, Value>,
    allowed: &[&str],
    tool: &str,
) -> Result<(), CrewError> {
    if let Some(extra) = fields.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid(format!("{extra}: not an argument of {tool}")));
    }
    Ok(())
}

fn optional_text(fields: &Map<String, Value>, key: &str) -> Result<Option<String>, CrewError> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.trim().to_owned())),
        Some(_) => Err(invalid(format!("{key}: must be text"))),
    }
}

fn required_text(fields: &Map<String, Value>, key: &str, tool: &str) -> Result<String, CrewError> {
    match optional_text(fields, key)? {
        Some(text) if !text.is_empty() => Ok(text),
        _ => Err(invalid(format!("{key}: required for {tool}"))),
    }
}

fn selected_items(fields: &Map<String, Value>) -> Result<Vec<SelectContextRestoreItem>, CrewError> {
    let Some(items) = fields.get("items") else {
        return Err(invalid("items: required for select"));
    };
    let Some(items) = items.as_array() else {
        return Err(invalid("items: must be an array"));
    };
    if items.is_empty() {
        return Err(invalid("Select 1 to 8 recorded items to restore."));
    }
    items
        .iter()
        .map(|item| {
            serde_json::from_value::<SelectContextRestoreItem>(item.clone())
                .map_err(|_| invalid("items: each item is { id, source_digest }"))
        })
        .collect()
}

fn tool_error(error: CoreError) -> CrewError {
    let code = match &error {
        CoreError::NotFound(_) => ErrorCode::NotAuthorized,
        CoreError::Refused { code, .. } => match *code {
            "untrusted_project" => ErrorCode::NotAuthorized,
            "restore_pending"
            | "restore_already_applied"
            | "restore_episode_superseded"
            | "restore_no_compaction" => ErrorCode::InvalidTransition,
            _ => ErrorCode::InvalidObject,
        },
        _ => ErrorCode::InvalidObject,
    };
    CrewError::new(code, error.public_message())
}

fn unauthorized(message: &str) -> CrewError {
    CrewError::new(ErrorCode::NotAuthorized, message)
}

impl Core {
    /// The current Crew worker/channel bot on its own active run; the Chief and other callers
    /// are refused. A worker tool acts only on this thread.
    fn own_worker_thread(&self, binding: &McpBinding) -> Result<String, CrewError> {
        let refused =
            || unauthorized("Only the current Crew worker can use its own recorded-context tools.");
        let worker = binding.scope.thread_id.as_str();
        let thread = self.store.thread(worker).map_err(|_| refused())?;
        if thread.project_id != binding.scope.project_id {
            return Err(refused());
        }
        match self.crew_caller(binding)? {
            Caller::Worker { task, .. } => {
                if is_final(&task.state) {
                    return Err(CrewError::new(ErrorCode::RunEnded, "this run has ended"));
                }
                if let Some(active) = thread.active_run.as_ref()
                    && active.id != binding.scope.run_id
                {
                    return Err(refused());
                }
            }
            Caller::ChannelBot => {
                let active = {
                    let reg = self
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.active_by_child.get(worker).cloned()
                };
                let Some(active) = active else {
                    return Err(refused());
                };
                if active.project_id != binding.scope.project_id
                    || thread
                        .active_run
                        .as_ref()
                        .is_none_or(|run| run.id != binding.scope.run_id)
                {
                    return Err(refused());
                }
            }
            Caller::Lead => return Err(refused()),
        }
        let project = self
            .store
            .project(&thread.project_id)
            .map_err(|_| refused())?;
        if !project.trusted {
            return Err(unauthorized(
                "Trust this project before restoring recorded context.",
            ));
        }
        Ok(worker.to_owned())
    }

    /// `crew_context_candidates`: the worker lists bounded candidates for its own thread/episode.
    pub(crate) async fn crew_context_candidates_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(
                ErrorCode::UnknownTool,
                CONTEXT_CANDIDATES_TOOL,
            ));
        }
        refuse_secret(args)?;
        let worker = self.own_worker_thread(binding)?;
        let fields = arguments(args, CONTEXT_CANDIDATES_TOOL)?;
        reject_unknown(fields, &["episode"], CONTEXT_CANDIDATES_TOOL)?;
        let episode = optional_text(fields, "episode")?;
        let candidates = self
            .context_restore_candidates_own(&worker, episode.as_deref())
            .map_err(tool_error)?;
        Ok(json!(candidates))
    }

    /// `crew_restore_context`: the Chief lists/selects/cancels for a worker in its parent
    /// conversation; a worker selects only its own recorded items. Never starts a run.
    pub(crate) async fn crew_restore_context_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, RESTORE_CONTEXT_TOOL));
        }
        refuse_secret(args)?;
        match self.crew_caller(binding)? {
            Caller::Lead => self.chief_restore_context(binding, args),
            Caller::Worker { .. } | Caller::ChannelBot => {
                self.worker_restore_context(binding, args)
            }
        }
    }

    fn chief_restore_context(
        &self,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let fields = arguments(args, RESTORE_CONTEXT_TOOL)?;
        let action = required_text(fields, "action", RESTORE_CONTEXT_TOOL)?;
        let allowed: &[&str] = match action.as_str() {
            "candidates" | "list" => &["action", "worker_thread_id", "episode"],
            "select" => &[
                "action",
                "worker_thread_id",
                "episode",
                "selection_id",
                "items",
            ],
            "cancel" => &["action", "worker_thread_id", "episode", "selection_id"],
            _ => &[
                "action",
                "worker_thread_id",
                "episode",
                "selection_id",
                "items",
            ],
        };
        reject_unknown(fields, allowed, RESTORE_CONTEXT_TOOL)?;
        let worker = required_text(fields, "worker_thread_id", RESTORE_CONTEXT_TOOL)?;
        let episode = optional_text(fields, "episode")?;
        let parent = binding.scope.thread_id.as_str();
        match action.as_str() {
            "candidates" | "list" => {
                let candidates = self
                    .crew_context_restore_candidates(parent, &worker, episode.as_deref())
                    .map_err(tool_error)?;
                Ok(json!(candidates))
            }
            "select" => {
                let items = selected_items(fields)?;
                let selection_id = optional_text(fields, "selection_id")?
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| format!("chief-{}", new_id()));
                let episode = match episode {
                    Some(episode) => episode,
                    None => self
                        .context_restore_episode(Some(parent), &worker)
                        .map_err(tool_error)?,
                };
                let request = SelectContextRestoreRequest {
                    worker_thread_id: worker,
                    episode,
                    selection_id,
                    items,
                };
                let state = self
                    .context_restore_select_as(parent, &request, ACTOR_CHIEF)
                    .map_err(tool_error)?;
                Ok(json!(state))
            }
            "cancel" => {
                let selection_id = required_text(fields, "selection_id", RESTORE_CONTEXT_TOOL)?;
                let episode = match episode {
                    Some(episode) => episode,
                    None => self
                        .context_restore_episode(Some(parent), &worker)
                        .map_err(tool_error)?,
                };
                let request = CancelContextRestoreRequest {
                    worker_thread_id: worker,
                    episode,
                    selection_id,
                };
                let state = self
                    .context_restore_cancel_as(parent, &request, ACTOR_CHIEF)
                    .map_err(tool_error)?;
                Ok(json!(state))
            }
            other => Err(invalid(format!(
                "action: unknown action '{other}'; use candidates, select or cancel"
            ))),
        }
    }

    fn worker_restore_context(
        &self,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let worker = self.own_worker_thread(binding)?;
        let fields = arguments(args, RESTORE_CONTEXT_TOOL)?;
        if fields.contains_key("worker_thread_id") {
            return Err(unauthorized(
                "A Crew worker restores only its own recorded context; worker_thread_id is not accepted.",
            ));
        }
        reject_unknown(
            fields,
            &["episode", "selection_id", "items"],
            RESTORE_CONTEXT_TOOL,
        )?;
        let items = selected_items(fields)?;
        let selection_id = optional_text(fields, "selection_id")?
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| format!("worker-{}", new_id()));
        let episode = match optional_text(fields, "episode")? {
            Some(episode) => episode,
            None => self
                .context_restore_episode(None, &worker)
                .map_err(tool_error)?,
        };
        let request = SelectContextRestoreRequest {
            worker_thread_id: worker.clone(),
            episode,
            selection_id,
            items,
        };
        let state = self
            .context_restore_select_own(&worker, &request, ACTOR_WORKER)
            .map_err(tool_error)?;
        Ok(json!(state))
    }
}
