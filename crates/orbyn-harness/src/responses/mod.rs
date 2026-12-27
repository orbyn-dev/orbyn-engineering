//! Pure OpenAI Responses API request builder and incremental SSE stream parser.
//! Zero network, OS, or storage dependencies.

mod parser;

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::event::TurnInput;
use crate::provider::{AdmittedProviderPlan, ProviderProtocol};
use crate::tools::ToolOutcome;

pub use parser::ResponsesStreamParser;

/// Local function tool definition for the OpenAI Responses API.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponsesToolDef {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Private route- and model-bound continuation item (e.g. encrypted reasoning).
/// `Debug` redacts `opaque_payload` so private reasoning never leaks.
#[derive(Clone, PartialEq, Eq)]
pub struct OpaqueContinuationItem {
    route: String,
    model: String,
    item_type: String,
    opaque_payload: Value,
}

impl OpaqueContinuationItem {
    pub fn new(
        route: impl Into<String>,
        model: impl Into<String>,
        item_type: impl Into<String>,
        opaque_payload: Value,
    ) -> Self {
        Self {
            route: route.into(),
            model: model.into(),
            item_type: item_type.into(),
            opaque_payload,
        }
    }

    pub fn is_valid_for(&self, route: &str, model: &str) -> bool {
        self.route == route && self.model == model
    }
}

impl fmt::Debug for OpaqueContinuationItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpaqueContinuationItem")
            .field("route", &self.route)
            .field("model", &self.model)
            .field("item_type", &self.item_type)
            .field("opaque_payload", &"[REDACTED]")
            .finish()
    }
}

/// Token usage from an OpenAI Responses terminal event (preserves missing fields, never double-counts reasoning).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponsesUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_read_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

impl ResponsesUsage {
    pub(crate) fn from_value(v: &Value) -> Option<Self> {
        let obj = v.as_object()?;
        Some(Self {
            input_tokens: obj.get("input_tokens").and_then(Value::as_u64),
            output_tokens: obj.get("output_tokens").and_then(Value::as_u64),
            cached_read_tokens: v
                .pointer("/input_tokens_details/cached_tokens")
                .and_then(Value::as_u64),
            reasoning_tokens: v
                .pointer("/output_tokens_details/reasoning_tokens")
                .and_then(Value::as_u64),
            total_tokens: obj.get("total_tokens").and_then(Value::as_u64),
        })
    }
}

/// Optional request settings for [`build_responses_request`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResponsesRequestOptions {
    pub instructions: Option<String>,
    pub continuation: Vec<OpaqueContinuationItem>,
    pub compacted_summary: Option<String>,
    pub include_encrypted_reasoning: bool,
    /// Optional reasoning effort (`"low"`, `"medium"`, `"high"`, `"xhigh"`).
    /// Emitted as `"reasoning": { "effort": ... }` only when explicitly set.
    pub reasoning_effort: Option<String>,
}

/// Errors produced by OpenAI Responses request construction or SSE stream parsing.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ResponsesError {
    #[error("admitted provider plan uses protocol {0:?}, expected OpenAiResponses")]
    WrongProtocol(ProviderProtocol),
    #[error("tools are not permitted for provider profile '{profile_id}'")]
    ToolsNotPermitted { profile_id: String },
    #[error("invalid tool definition: {0}")]
    InvalidToolDefinition(String),
    #[error("remote hosted tool '{0}' is not permitted")]
    RemoteHostedToolRejected(String),
    #[error("invalid UTF-8 sequence in SSE stream")]
    InvalidUtf8,
    #[error("malformed SSE frame: {0}")]
    MalformedFrame(String),
    #[error(
        "incomplete function call arguments for item '{item_id}' (call_id '{call_id}'): {reason}"
    )]
    IncompleteToolArguments {
        item_id: String,
        call_id: String,
        reason: String,
    },
    #[error("response incomplete: {0}")]
    ResponseIncomplete(String),
    #[error("response failed: {0}")]
    ResponseFailed(String),
    #[error("provider stream error: {0}")]
    StreamError(String),
    #[error("stream ended before a terminal response event")]
    UnexpectedEof,
}

/// Returns `true` for any OpenAI remote hosted tool item or tool type.
pub fn is_remote_hosted_tool_type(kind: &str) -> bool {
    const HOSTED: &[&str] = &[
        "web_search",
        "web_search_preview",
        "file_search",
        "code_interpreter",
        "computer_use_preview",
        "image_generation",
        "mcp",
        "mcp_list_tools",
        "mcp_approval_request",
        "local_shell",
    ];
    HOSTED.contains(&kind) || (kind.ends_with("_call") && kind != "function_call")
}

/// Builds a stateless (`"store": false`) OpenAI Responses streaming request JSON payload.
pub fn build_responses_request(
    plan: &AdmittedProviderPlan,
    input: &TurnInput,
    tools: &[ResponsesToolDef],
    opts: &ResponsesRequestOptions,
) -> Result<Value, ResponsesError> {
    if plan.protocol != ProviderProtocol::OpenAiResponses {
        return Err(ResponsesError::WrongProtocol(plan.protocol));
    }
    if !tools.is_empty() && !plan.tools_permitted {
        return Err(ResponsesError::ToolsNotPermitted {
            profile_id: plan.profile_id.clone(),
        });
    }

    let mut items = Vec::new();
    let push_msg = |items: &mut Vec<Value>, role: &str, text: &str| {
        items.push(json!({"type": "message", "role": role, "content": [{"type": "input_text", "text": text}]}));
    };
    if let Some(s) = opts
        .compacted_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        push_msg(&mut items, "developer", s);
    }
    if !input.context.trim().is_empty() {
        push_msg(&mut items, "developer", &input.context);
    }
    let mut content = vec![json!({"type":"input_text","text":input.user_prompt})];
    content.extend(
        input
            .images
            .iter()
            .map(|image| json!({"type":"input_image","image_url":image.data_url()})),
    );
    items.push(json!({"type":"message","role":"user","content":content}));

    for item in &opts.continuation {
        if !item.is_valid_for(&plan.normalized_route, &plan.requested_model) {
            continue;
        }
        if is_remote_hosted_tool_type(&item.item_type) {
            return Err(ResponsesError::RemoteHostedToolRejected(
                item.item_type.clone(),
            ));
        }
        if let Some(payload_ty) = item.opaque_payload.get("type").and_then(Value::as_str)
            && is_remote_hosted_tool_type(payload_ty)
        {
            return Err(ResponsesError::RemoteHostedToolRejected(
                payload_ty.to_owned(),
            ));
        }
        items.push(item.opaque_payload.clone());
    }

    for res in &input.tool_results {
        if res.call_id.trim().is_empty() {
            return Err(ResponsesError::InvalidToolDefinition(
                "empty tool_result call_id".into(),
            ));
        }
        let out = match &res.outcome {
            ToolOutcome::Completed { content, .. } => content.clone(),
            ToolOutcome::Denied { reason } => format!("denied: {reason}"),
            ToolOutcome::Failed { reason } => format!("failed: {reason}"),
            ToolOutcome::Cancelled => "cancelled".into(),
        };
        items.push(json!({"type": "function_call_output", "call_id": res.call_id, "output": out}));
    }

    let mut map = serde_json::Map::new();
    map.insert("model".into(), Value::String(plan.requested_model.clone()));
    map.insert("stream".into(), Value::Bool(true));
    map.insert("store".into(), Value::Bool(false));
    map.insert("input".into(), Value::Array(items));
    if let Some(inst) = opts
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        map.insert("instructions".into(), Value::String(inst.to_owned()));
    }
    if opts.include_encrypted_reasoning {
        map.insert("include".into(), json!(["reasoning.encrypted_content"]));
    }
    if let Some(effort) = opts
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        map.insert("reasoning".into(), json!({ "effort": effort }));
    }
    if !tools.is_empty() {
        let mut wire = Vec::with_capacity(tools.len());
        for t in tools {
            let name = t.name.trim();
            if name.is_empty() {
                return Err(ResponsesError::InvalidToolDefinition(
                    "empty tool name".into(),
                ));
            }
            wire.push(json!({"type": "function", "name": name, "description": t.description, "parameters": t.parameters}));
        }
        map.insert("tools".into(), Value::Array(wire));
    }
    Ok(Value::Object(map))
}

#[cfg(test)]
mod tests;
