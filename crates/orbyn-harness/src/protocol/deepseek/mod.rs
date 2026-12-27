//! Pure DeepSeek direct Chat Completions and Anthropic Messages protocol profiles.
//! Zero network, OS, or storage dependencies.

#[cfg(test)]
mod tests;
mod thinking;
pub use thinking::DeepSeekThinking;

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::event::TurnInput;
use crate::protocol::anthropic_messages::{AnthropicRequestOptions, build_anthropic_request};
use crate::protocol::openai_chat::{
    ChatRequestOptions, build_chat_request_with_options, parse_openai_usage,
};
use crate::protocol::{ProtocolError, ToolDefinition, UsageDelta};
use crate::provider::{AdmittedProviderPlan, ProviderProtocol};

/// Official DeepSeek OpenAI-compatible Chat Completions endpoint.
pub const DEEPSEEK_CHAT_ROUTE: &str = "https://api.deepseek.com/chat/completions";
/// Official DeepSeek Anthropic-compatible base URL.
pub const DEEPSEEK_MESSAGES_BASE: &str = "https://api.deepseek.com/anthropic";
/// Official DeepSeek Anthropic-compatible Messages endpoint.
pub const DEEPSEEK_MESSAGES_ROUTE: &str = "https://api.deepseek.com/anthropic/v1/messages";

/// Explicitly pinned DeepSeek API route kind (never hidden cross-protocol translation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeepSeekRouteKind {
    ChatCompletions,
    AnthropicMessages,
}

impl DeepSeekRouteKind {
    pub const fn expected_protocol(self) -> ProviderProtocol {
        match self {
            Self::ChatCompletions => ProviderProtocol::OpenAiChatCompletions,
            Self::AnthropicMessages => ProviderProtocol::AnthropicMessages,
        }
    }

    pub const fn default_route(self) -> &'static str {
        match self {
            Self::ChatCompletions => DEEPSEEK_CHAT_ROUTE,
            Self::AnthropicMessages => DEEPSEEK_MESSAGES_ROUTE,
        }
    }

    pub fn validate_plan(self, plan: &AdmittedProviderPlan) -> Result<(), DeepSeekError> {
        let expected = self.expected_protocol();
        if plan.protocol != expected {
            return Err(DeepSeekError::RouteProtocolMismatch {
                route_kind: self,
                expected,
                actual: plan.protocol,
            });
        }
        Ok(())
    }
}

/// Published per-route DeepSeek capability matrix (supported vs. unsupported/ignored).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepSeekFeatureMatrix {
    pub route_kind: DeepSeekRouteKind,
    pub protocol: ProviderProtocol,
    pub thinking_with_tools: bool,
    pub reasoning_content_required: bool,
    pub prompt_cache_hit_miss_counters: bool,
    /// Always `false` on Messages route: ignored `cache_control` is treated as unsupported.
    pub cache_control_supported: bool,
    pub tool_choice_supported: bool,
    pub reasoner_sampling_params_supported: bool,
}

impl DeepSeekFeatureMatrix {
    pub const fn for_route(route_kind: DeepSeekRouteKind) -> Self {
        let is_chat = matches!(route_kind, DeepSeekRouteKind::ChatCompletions);
        Self {
            route_kind,
            protocol: route_kind.expected_protocol(),
            thinking_with_tools: true,
            reasoning_content_required: is_chat,
            prompt_cache_hit_miss_counters: is_chat,
            cache_control_supported: false,
            tool_choice_supported: true,
            reasoner_sampling_params_supported: false,
        }
    }
}

/// Returns the published side-by-side feature matrix for both direct DeepSeek routes.
pub const fn compare_deepseek_routes() -> [DeepSeekFeatureMatrix; 2] {
    [
        DeepSeekFeatureMatrix::for_route(DeepSeekRouteKind::ChatCompletions),
        DeepSeekFeatureMatrix::for_route(DeepSeekRouteKind::AnthropicMessages),
    ]
}

/// Typed errors for DeepSeek direct profiles. Never carries raw reasoning or secrets.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DeepSeekError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error(
        "DeepSeek route {route_kind:?} requires {expected:?}, got {actual:?} (no hidden translation)"
    )]
    RouteProtocolMismatch {
        route_kind: DeepSeekRouteKind,
        expected: ProviderProtocol,
        actual: ProviderProtocol,
    },
    #[error(
        "missing reasoning_content for DeepSeek turn '{turn_id}' on '{model}' ({reason}); pause and request fresh context"
    )]
    MissingReasoningContinuation {
        route: String,
        model: String,
        turn_id: String,
        reason: String,
    },
    #[error("unsupported DeepSeek parameter '{parameter}' for {context}: {reason}")]
    UnsupportedParameter {
        parameter: String,
        context: String,
        reason: String,
    },
    #[error("unsupported DeepSeek feature '{feature}' on {route_kind:?}: {reason}")]
    UnsupportedFeature {
        route_kind: DeepSeekRouteKind,
        feature: String,
        reason: String,
    },
}

/// Private route+model+turn-bound `reasoning_content` store (`Debug` always redacts).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DeepSeekReasoningContinuation {
    entries: BTreeMap<(String, String, String), String>,
}

impl DeepSeekReasoningContinuation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(
        &mut self,
        route: impl Into<String>,
        model: impl Into<String>,
        turn_id: impl Into<String>,
        reasoning_content: impl Into<String>,
    ) {
        let (route, model, turn_id) = (route.into(), model.into(), turn_id.into());
        if route.is_empty() || model.is_empty() || turn_id.is_empty() {
            return;
        }
        let key = (route, model, turn_id);
        let reasoning = reasoning_content.into();
        if reasoning.trim().is_empty() {
            self.entries.remove(&key);
        } else {
            self.entries.insert(key, reasoning);
        }
    }

    pub fn has_for(&self, route: &str, model: &str, turn_id: &str) -> bool {
        self.get_for(route, model, turn_id).is_some()
    }

    pub fn remove(&mut self, route: &str, model: &str, turn_id: &str) -> bool {
        self.entries
            .remove(&(route.to_owned(), model.to_owned(), turn_id.to_owned()))
            .is_some()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn get_for(&self, route: &str, model: &str, turn_id: &str) -> Option<&str> {
        self.entries
            .get(&(route.to_owned(), model.to_owned(), turn_id.to_owned()))
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }

    fn diagnose_missing(&self, route: &str, model: &str, turn_id: &str) -> String {
        if self.entries.is_empty() {
            "no prior reasoning_content recorded (for example after interruption)".into()
        } else if self
            .entries
            .keys()
            .any(|(r, m, t)| t == turn_id && (r != route || m != model))
        {
            "prior reasoning_content belongs to a different route or model".into()
        } else {
            "no prior reasoning_content recorded for this turn".into()
        }
    }
}

impl fmt::Debug for DeepSeekReasoningContinuation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for key in self.entries.keys() {
            map.entry(key, &"[REDACTED]");
        }
        map.finish()
    }
}

/// Explicit tool-selection policy for DeepSeek requests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeepSeekToolChoice {
    Auto,
    None,
    Required,
    Function(String),
}

impl DeepSeekToolChoice {
    fn validate(&self, tools: &[ToolDefinition], context: &str) -> Result<(), DeepSeekError> {
        let err = |reason: String| DeepSeekError::UnsupportedParameter {
            parameter: "tool_choice".into(),
            context: context.into(),
            reason,
        };
        match self {
            Self::None => Ok(()),
            Self::Auto | Self::Required if tools.is_empty() => {
                Err(err("tool_choice requires at least one declared tool".into()))
            }
            Self::Auto | Self::Required => Ok(()),
            Self::Function(name) => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    Err(err("tool_choice function name must not be empty".into()))
                } else if !tools.iter().any(|t| t.name.trim() == trimmed) {
                    Err(err(format!(
                        "tool_choice function '{trimmed}' not in declared tools"
                    )))
                } else {
                    Ok(())
                }
            }
        }
    }

    fn encode_openai(&self) -> Value {
        match self {
            Self::Auto => json!("auto"),
            Self::None => json!("none"),
            Self::Required => json!("required"),
            Self::Function(n) => json!({"type": "function", "function": {"name": n.trim()}}),
        }
    }

    fn encode_anthropic(&self) -> Value {
        match self {
            Self::Auto => json!({"type": "auto"}),
            Self::None => json!({"type": "none"}),
            Self::Required => json!({"type": "any"}),
            Self::Function(n) => json!({"type": "tool", "name": n.trim()}),
        }
    }
}

/// Request options for DeepSeek direct Chat Completions profiles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeepSeekChatOptions {
    pub thinking: DeepSeekThinking,
    pub base: ChatRequestOptions,
    pub thinking_enabled: bool,
    pub tool_choice: Option<DeepSeekToolChoice>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub frequency_penalty: Option<f64>,
}

/// Request options for DeepSeek direct Anthropic Messages profiles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeepSeekMessagesOptions {
    pub thinking: DeepSeekThinking,
    pub base: AnthropicRequestOptions,
    pub tool_choice: Option<DeepSeekToolChoice>,
}

/// Returns `true` when `model` is a DeepSeek reasoner model with thinking active.
pub fn is_deepseek_thinking_model(model: &str) -> bool {
    let normalized = model.trim().to_ascii_lowercase();
    normalized == "deepseek-reasoner" || normalized.starts_with("deepseek-reasoner-")
}

/// Builds a DeepSeek direct Chat Completions request payload with thinking-mode
/// `reasoning_content` enforcement, parameter validation, and explicit `tool_choice`.
pub fn build_deepseek_chat_request(
    plan: &AdmittedProviderPlan,
    input: &TurnInput,
    tools: &[ToolDefinition],
    options: &DeepSeekChatOptions,
    continuation: &DeepSeekReasoningContinuation,
) -> Result<Value, DeepSeekError> {
    DeepSeekRouteKind::ChatCompletions.validate_plan(plan)?;
    let prior = continuation.get_for(&plan.normalized_route, &plan.requested_model, &input.run_id);
    let thinking_active = options.thinking.active(
        options.thinking_enabled
            || is_deepseek_thinking_model(&plan.requested_model)
            || prior.is_some(),
    );

    validate_sampling_params(options, thinking_active)?;
    if let Some(tc) = &options.tool_choice {
        tc.validate(tools, "deepseek chat completions")?;
    }

    let mut payload = build_chat_request_with_options(plan, input, tools, &options.base)?;

    if thinking_active && !input.tool_results.is_empty() {
        let reasoning = prior.ok_or_else(|| DeepSeekError::MissingReasoningContinuation {
            route: plan.normalized_route.clone(),
            model: plan.requested_model.clone(),
            turn_id: input.run_id.clone(),
            reason: continuation.diagnose_missing(
                &plan.normalized_route,
                &plan.requested_model,
                &input.run_id,
            ),
        })?;

        if let Some(messages) = payload.get_mut("messages").and_then(Value::as_array_mut) {
            for msg in messages {
                let is_tool_turn = msg.get("role").and_then(Value::as_str) == Some("assistant")
                    && msg.get("tool_calls").and_then(Value::as_array).is_some();
                if is_tool_turn && let Some(obj) = msg.as_object_mut() {
                    obj.insert(
                        "reasoning_content".into(),
                        Value::String(reasoning.to_owned()),
                    );
                }
            }
        }
    }

    if let Some(obj) = payload.as_object_mut() {
        if options.thinking_enabled && !is_deepseek_thinking_model(&plan.requested_model) {
            obj.insert("thinking".into(), json!({"type": "enabled"}));
        }
        if let Some(tc) = &options.tool_choice {
            obj.insert("tool_choice".into(), tc.encode_openai());
        }
        if !thinking_active {
            for (k, v) in [
                ("temperature", options.temperature),
                ("top_p", options.top_p),
                ("presence_penalty", options.presence_penalty),
                ("frequency_penalty", options.frequency_penalty),
            ] {
                if let Some(val) = v {
                    obj.insert(k.into(), json!(val));
                }
            }
        }
    }

    options
        .thinking
        .apply(&mut payload, DeepSeekRouteKind::ChatCompletions);
    Ok(payload)
}

fn validate_sampling_params(
    options: &DeepSeekChatOptions,
    thinking_active: bool,
) -> Result<(), DeepSeekError> {
    for (name, value) in [
        ("temperature", options.temperature),
        ("top_p", options.top_p),
        ("presence_penalty", options.presence_penalty),
        ("frequency_penalty", options.frequency_penalty),
    ] {
        let Some(v) = value else { continue };
        if thinking_active {
            return Err(DeepSeekError::UnsupportedParameter {
                parameter: name.into(),
                context: "deepseek thinking mode".into(),
                reason: format!("{name} is unsupported on DeepSeek thinking/reasoner turns"),
            });
        }
        if !v.is_finite() {
            return Err(DeepSeekError::UnsupportedParameter {
                parameter: name.into(),
                context: "deepseek chat completions".into(),
                reason: format!("{name} must be finite"),
            });
        }
    }
    Ok(())
}

/// Builds a DeepSeek direct `/anthropic/v1/messages` request payload with
/// `enable_cache_control: false` enforced (rejecting `true` as unsupported).
pub fn build_deepseek_messages_request(
    plan: &AdmittedProviderPlan,
    input: &TurnInput,
    tools: &[ToolDefinition],
    options: &DeepSeekMessagesOptions,
) -> Result<Value, DeepSeekError> {
    DeepSeekRouteKind::AnthropicMessages.validate_plan(plan)?;
    if options.base.enable_cache_control {
        return Err(DeepSeekError::UnsupportedFeature {
            route_kind: DeepSeekRouteKind::AnthropicMessages,
            feature: "cache_control".into(),
            reason: "DeepSeek /anthropic/v1/messages ignores cache_control; treated as unsupported"
                .into(),
        });
    }
    if let Some(tc) = &options.tool_choice {
        tc.validate(tools, "deepseek anthropic messages")?;
    }

    let mut payload = build_anthropic_request(plan, input, tools, &options.base)?;

    if let Some(tc) = &options.tool_choice
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("tool_choice".into(), tc.encode_anthropic());
    }
    options
        .thinking
        .apply(&mut payload, DeepSeekRouteKind::AnthropicMessages);
    Ok(payload)
}

/// Reconciles DeepSeek native `prompt_cache_hit_tokens` and `prompt_cache_miss_tokens`
/// alongside standard `prompt_tokens`/`completion_tokens`/`reasoning_tokens` without double-counting.
pub fn reconcile_deepseek_cache_usage(raw_usage: &Value) -> UsageDelta {
    let base = parse_openai_usage(raw_usage);
    let hit = raw_usage
        .pointer("/prompt_cache_hit_tokens")
        .and_then(Value::as_u64);
    let miss = raw_usage
        .pointer("/prompt_cache_miss_tokens")
        .and_then(Value::as_u64);
    let cached_read_tokens = hit.or(base.cached_read_tokens);
    let input_tokens = base.input_tokens.or_else(|| match (hit, miss) {
        (Some(h), Some(m)) => Some(h.saturating_add(m)),
        _ => hit.or(miss),
    });
    let output_tokens = base.output_tokens;
    let total_tokens = base.total_tokens.or_else(|| {
        input_tokens
            .zip(output_tokens)
            .map(|(i, o)| i.saturating_add(o))
    });
    UsageDelta {
        input_tokens,
        output_tokens,
        cached_read_tokens,
        cache_write_tokens: None,
        reasoning_tokens: base.reasoning_tokens,
        total_tokens,
    }
}
