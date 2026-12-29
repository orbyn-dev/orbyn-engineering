//! Pure Anthropic Messages request encoder and streaming SSE parser.
//! Zero network, OS, or storage dependencies.

mod parser;

pub use parser::{AnthropicMessagesStreamParser, parse_anthropic_usage};

use std::fmt;

use serde_json::{Value, json};

use crate::event::TurnInput;
use crate::protocol::openai_chat::format_tool_outcome;
use crate::protocol::{ProtocolError, ToolDefinition};
use crate::provider::{AdmittedProviderPlan, ProviderProtocol};
use crate::tools::ToolOutcome;

/// Default Anthropic API version header value.
pub const DEFAULT_ANTHROPIC_VERSION: &str = "2023-06-01";

/// Private route-and-model-bound continuation block (`thinking` or `redacted_thinking`).
/// `Debug` redacts `opaque_payload`, and [`Self::is_valid_for`] prevents cross-route/model reuse.
#[derive(Clone, PartialEq, Eq)]
pub struct AnthropicSignedBlock {
    route: String,
    model: String,
    block_type: String,
    opaque_payload: Value,
}

impl AnthropicSignedBlock {
    pub fn new(
        route: impl Into<String>,
        model: impl Into<String>,
        block_type: impl Into<String>,
        opaque_payload: Value,
    ) -> Self {
        Self {
            route: route.into(),
            model: model.into(),
            block_type: block_type.into(),
            opaque_payload,
        }
    }

    pub fn route(&self) -> &str {
        &self.route
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn block_type(&self) -> &str {
        &self.block_type
    }

    pub fn is_valid_for(&self, route: &str, model: &str) -> bool {
        !self.route.is_empty()
            && !self.model.is_empty()
            && self.route == route
            && self.model == model
    }
}

impl fmt::Debug for AnthropicSignedBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicSignedBlock")
            .field("route", &self.route)
            .field("model", &self.model)
            .field("block_type", &self.block_type)
            .field("opaque_payload", &"[REDACTED]")
            .finish()
    }
}

/// Options controlling Anthropic Messages request encoding and transport headers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnthropicRequestOptions {
    pub max_tokens: u32,
    pub anthropic_version: String,
    pub enable_cache_control: bool,
    pub signed_continuation: Vec<AnthropicSignedBlock>,
    /// Optional extended-thinking token budget (`>= 1024`).
    /// Omitted unless explicitly set so non-thinking models are unaffected.
    pub thinking_budget_tokens: Option<u32>,
    /// Some(false) explicitly turns thinking off. None leaves the mode unset.
    pub adaptive_thinking: Option<bool>,
    pub output_effort: Option<String>,
}

impl Default for AnthropicRequestOptions {
    fn default() -> Self {
        Self {
            max_tokens: 4096,
            anthropic_version: DEFAULT_ANTHROPIC_VERSION.to_owned(),
            enable_cache_control: false,
            signed_continuation: Vec::new(),
            thinking_budget_tokens: None,
            adaptive_thinking: None,
            output_effort: None,
        }
    }
}

/// Builds a native Anthropic Messages streaming request payload from an admitted plan.
pub fn build_anthropic_request(
    plan: &AdmittedProviderPlan,
    input: &TurnInput,
    tools: &[ToolDefinition],
    opts: &AnthropicRequestOptions,
) -> Result<Value, ProtocolError> {
    if plan.protocol != ProviderProtocol::AnthropicMessages {
        return Err(ProtocolError::ProtocolMismatch {
            expected: ProviderProtocol::AnthropicMessages,
            actual: plan.protocol,
        });
    }
    if !tools.is_empty() && !plan.tools_permitted {
        return Err(ProtocolError::ToolsNotPermitted {
            profile_id: plan.profile_id.clone(),
        });
    }
    if opts.max_tokens == 0 {
        return Err(ProtocolError::ProviderError(
            "max_tokens must be greater than zero".into(),
        ));
    }

    if (opts.adaptive_thinking.is_some() && opts.thinking_budget_tokens.is_some())
        || opts
            .output_effort
            .as_deref()
            .is_some_and(|level| !matches!(level, "low" | "medium" | "high" | "xhigh" | "max"))
    {
        return Err(ProtocolError::ProviderError(
            "Invalid Messages thinking configuration".into(),
        ));
    }
    let effective_max_tokens = match opts.thinking_budget_tokens.filter(|&b| b >= 1024) {
        Some(budget) => opts.max_tokens.max(budget.saturating_add(4096)),
        None => opts.max_tokens,
    };
    let mut body = serde_json::Map::new();
    body.insert("model".into(), json!(plan.requested_model));
    body.insert("max_tokens".into(), json!(effective_max_tokens));
    body.insert("stream".into(), Value::Bool(true));
    if let Some(budget) = opts.thinking_budget_tokens.filter(|&b| b >= 1024) {
        body.insert(
            "thinking".into(),
            json!({ "type": "enabled", "budget_tokens": budget }),
        );
    }

    if let Some(adaptive) = opts.adaptive_thinking {
        let mode = if adaptive { "adaptive" } else { "disabled" };
        body.insert("thinking".into(), json!({"type":mode}));
    }
    if let Some(level) = &opts.output_effort {
        body.insert("output_config".into(), json!({"effort":level}));
    }
    if !input.context.trim().is_empty() {
        let sys = if opts.enable_cache_control {
            json!({"type": "text", "text": input.context, "cache_control": {"type": "ephemeral"}})
        } else {
            json!({"type": "text", "text": input.context})
        };
        body.insert("system".into(), Value::Array(vec![sys]));
    }

    let user_content = if input.images.is_empty() {
        Value::String(input.user_prompt.clone())
    } else {
        let mut parts = vec![json!({"type":"text","text":input.user_prompt})];
        parts.extend(input.images.iter().map(|image| json!({"type":"image","source":{"type":"base64","media_type":image.media_type(),"data":image.encoded()}})));
        Value::Array(parts)
    };
    let mut messages = vec![json!({"role": "user", "content": user_content})];
    if !input.tool_results.is_empty() {
        let mut assistant_content: Vec<Value> = opts
            .signed_continuation
            .iter()
            .filter(|b| b.is_valid_for(&plan.normalized_route, &plan.requested_model))
            .map(|b| b.opaque_payload.clone())
            .collect();
        for r in &input.tool_results {
            let input_val = r
                .arguments
                .as_ref()
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            assistant_content.push(
                json!({"type": "tool_use", "id": r.call_id, "name": r.name, "input": input_val}),
            );
        }
        messages.push(json!({"role": "assistant", "content": assistant_content}));

        // Anthropic requires `tool_result` blocks FIRST in the following user message.
        let user_content: Vec<Value> = input
            .tool_results
            .iter()
            .map(|r| {
                let is_err = matches!(
                    r.outcome,
                    ToolOutcome::Denied { .. }
                        | ToolOutcome::Failed { .. }
                        | ToolOutcome::Cancelled
                );
                let content = format_tool_outcome(&r.outcome);
                if is_err {
                    json!({
                        "type": "tool_result",
                        "tool_use_id": r.call_id,
                        "content": content,
                        "is_error": true,
                    })
                } else {
                    json!({
                        "type": "tool_result",
                        "tool_use_id": r.call_id,
                        "content": content,
                    })
                }
            })
            .collect();
        messages.push(json!({"role": "user", "content": user_content}));
    }
    body.insert("messages".into(), Value::Array(messages));

    if !tools.is_empty() {
        let mut encoded = Vec::with_capacity(tools.len());
        for tool in tools {
            let name = tool.name.trim();
            if name.is_empty() {
                return Err(ProtocolError::InvalidToolDefinition(
                    "tool name must not be empty".into(),
                ));
            }
            encoded.push(json!({
                "name": name,
                "description": tool.description,
                "input_schema": tool.parameters,
            }));
        }
        body.insert("tools".into(), Value::Array(encoded));
    }

    Ok(Value::Object(body))
}
