//! Pure OpenAI Chat Completions request encoder and streaming SSE parser.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde_json::{Value, json};

use crate::event::TurnInput;
use crate::model::ModelChunk;
use crate::protocol::{ProtocolError, SseLineDecoder, StreamUsage, ToolDefinition, UsageDelta};
use crate::provider::{AdmittedProviderPlan, ProviderProtocol};
use crate::tools::{ToolOutcome, ToolProposal};

/// Options controlling optional Chat Completions request fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatRequestOptions {
    /// Whether to send `stream_options: {"include_usage": true}`.
    /// Defaults to `true`; disable for local servers that reject `stream_options`.
    pub include_usage: bool,
    /// Optional reasoning effort (`"low"`, `"medium"`, `"high"`, `"xhigh"`).
    /// Omitted unless explicitly set so non-reasoning models are unaffected.
    pub reasoning_effort: Option<String>,
}

impl Default for ChatRequestOptions {
    fn default() -> Self {
        Self {
            include_usage: true,
            reasoning_effort: None,
        }
    }
}

/// Builds an OpenAI Chat Completions streaming request payload using default options.
pub fn build_chat_request(
    plan: &AdmittedProviderPlan,
    input: &TurnInput,
    tools: &[ToolDefinition],
) -> Result<Value, ProtocolError> {
    build_chat_request_with_options(plan, input, tools, &ChatRequestOptions::default())
}

/// Builds an OpenAI Chat Completions streaming request payload from an admitted plan.
///
/// Rejects protocol mismatches and unpermitted tools before sending, preserves
/// original tool-call arguments in history, and always uses `plan.requested_model`.
pub fn build_chat_request_with_options(
    plan: &AdmittedProviderPlan,
    input: &TurnInput,
    tools: &[ToolDefinition],
    options: &ChatRequestOptions,
) -> Result<Value, ProtocolError> {
    if plan.protocol != ProviderProtocol::OpenAiChatCompletions {
        return Err(ProtocolError::ProtocolMismatch {
            expected: ProviderProtocol::OpenAiChatCompletions,
            actual: plan.protocol,
        });
    }
    if !tools.is_empty() && !plan.tools_permitted {
        return Err(ProtocolError::ToolsNotPermitted {
            profile_id: plan.profile_id.clone(),
        });
    }

    let mut messages = Vec::new();
    if !input.context.trim().is_empty() {
        messages.push(json!({"role": "system", "content": input.context}));
    }
    let user_content = if input.images.is_empty() {
        Value::String(input.user_prompt.clone())
    } else {
        let mut parts = vec![json!({"type":"text","text":input.user_prompt})];
        parts.extend(
            input
                .images
                .iter()
                .map(|image| json!({"type":"image_url","image_url":{"url":image.data_url()}})),
        );
        Value::Array(parts)
    };
    messages.push(json!({"role": "user", "content": user_content}));

    if !input.tool_results.is_empty() {
        let calls: Vec<Value> = input
            .tool_results
            .iter()
            .map(|r| {
                let args = r
                    .arguments
                    .as_ref()
                    .and_then(|v| serde_json::to_string(v).ok())
                    .unwrap_or_else(|| "{}".into());
                json!({
                    "id": r.call_id,
                    "type": "function",
                    "function": {"name": r.name, "arguments": args}
                })
            })
            .collect();
        messages.push(json!({"role": "assistant", "content": Value::Null, "tool_calls": calls}));
        for r in &input.tool_results {
            messages.push(json!({
                "role": "tool",
                "tool_call_id": r.call_id,
                "content": format_tool_outcome(&r.outcome),
            }));
        }
    }

    let mut body = serde_json::Map::new();
    body.insert("model".into(), json!(plan.requested_model));
    body.insert("messages".into(), Value::Array(messages));
    body.insert("stream".into(), Value::Bool(true));
    if options.include_usage {
        body.insert("stream_options".into(), json!({"include_usage": true}));
    }
    if let Some(effort) = options
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        body.insert("reasoning_effort".into(), json!(effort));
    }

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
                "type": "function",
                "function": {"name": name, "description": tool.description, "parameters": tool.parameters}
            }));
        }
        body.insert("tools".into(), Value::Array(encoded));
    }

    Ok(Value::Object(body))
}

pub(super) fn format_tool_outcome(outcome: &ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Completed {
            content,
            truncated: false,
        } => content.clone(),
        ToolOutcome::Completed {
            content,
            truncated: true,
        } => format!("{content}\n[truncated]"),
        ToolOutcome::Denied { reason } => format!("denied: {reason}"),
        ToolOutcome::Failed { reason } => format!("failed: {reason}"),
        ToolOutcome::Cancelled => "cancelled".into(),
    }
}

#[derive(Clone, Debug, Default)]
struct PendingToolCall {
    id: String,
    name: String,
    arguments: String,
}

/// Incremental parser for OpenAI Chat Completions SSE streams.
///
/// Buffers multi-line `data:` events until blank line or EOF, accumulates
/// fragmented tool-call arguments by `(choice_index, tool_call_index)`, and only
/// validates and emits [`ModelChunk::ToolCall`] after a clean terminal finish.
#[derive(Clone, Default)]
pub struct ChatCompletionsStreamParser {
    decoder: SseLineDecoder,
    pending_data: Vec<String>,
    tool_calls: BTreeMap<(u32, u32), PendingToolCall>,
    finish_reasons: BTreeMap<u32, String>,
    usage: StreamUsage,
    refusal: String,
    reasoning_content: String,
    saw_done: bool,
    completed: bool,
}

impl fmt::Debug for ChatCompletionsStreamParser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatCompletionsStreamParser")
            .field("decoder", &self.decoder)
            .field("pending_data_len", &self.pending_data.len())
            .field("tool_calls", &self.tool_calls)
            .field("finish_reasons", &self.finish_reasons)
            .field("usage", &self.usage)
            .field("refusal", &self.refusal)
            .field("reasoning_content", &"[REDACTED]")
            .field("saw_done", &self.saw_done)
            .field("completed", &self.completed)
            .finish()
    }
}

impl ChatCompletionsStreamParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw transport bytes through the UTF-8 SSE decoder and parses any completed frames.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Result<Vec<ModelChunk>, ProtocolError> {
        let mut out = Vec::new();
        for line in self.decoder.push(bytes)? {
            out.extend(self.push_sse_line(&line)?);
        }
        Ok(out)
    }

    /// Feeds one decoded SSE line. Consecutive `data:` lines are buffered and
    /// dispatched as one event on a blank line (or at EOF in [`Self::finish`]).
    pub fn push_sse_line(&mut self, line: &str) -> Result<Vec<ModelChunk>, ProtocolError> {
        if self.completed {
            return Ok(Vec::new());
        }
        if line.is_empty() {
            return self.dispatch_pending_event();
        }
        if line.starts_with(':') {
            return Ok(Vec::new());
        }
        if let Some(raw) = line.strip_prefix("data:") {
            let value = raw.strip_prefix(' ').unwrap_or(raw);
            self.pending_data.push(value.to_owned());
        }
        Ok(Vec::new())
    }

    fn dispatch_pending_event(&mut self) -> Result<Vec<ModelChunk>, ProtocolError> {
        if self.pending_data.is_empty() {
            return Ok(Vec::new());
        }
        let joined = std::mem::take(&mut self.pending_data).join("\n");
        let payload = joined.trim();
        if payload.is_empty() {
            return Ok(Vec::new());
        }
        if payload == "[DONE]" {
            self.saw_done = true;
            return self.finalize();
        }

        let frame: Value = serde_json::from_str(payload)
            .map_err(|err| ProtocolError::InvalidJson(err.to_string()))?;

        if let Some(error_obj) = frame.get("error") {
            let msg = error_obj
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("upstream stream error");
            return Err(ProtocolError::ProviderError(msg.to_owned()));
        }
        if let Some(usage_val) = frame.get("usage").filter(|v| v.is_object()) {
            self.usage.observe(parse_openai_usage(usage_val));
        }

        let mut chunks = Vec::new();
        if let Some(choices) = frame.get("choices").and_then(Value::as_array) {
            for choice in choices {
                self.consume_choice(choice, &mut chunks)?;
            }
        }
        Ok(chunks)
    }

    fn consume_choice(
        &mut self,
        choice: &Value,
        chunks: &mut Vec<ModelChunk>,
    ) -> Result<(), ProtocolError> {
        let choice_idx = u32_field(choice, "index").unwrap_or(0);
        if let Some(delta) = choice.get("delta").and_then(Value::as_object) {
            if let Some(r) = non_empty_str(delta.get("refusal")) {
                self.refusal.push_str(r);
            }
            if let Some(rc) = non_empty_str(delta.get("reasoning_content")) {
                self.reasoning_content.push_str(rc);
            }
            if let Some(c) = non_empty_str(delta.get("content")) {
                chunks.push(ModelChunk::TextDelta(c.to_owned()));
            }
            if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                for (pos, tc) in tcs.iter().enumerate() {
                    let tc_idx = match tc.get("index") {
                        None | Some(Value::Null)
                            if tc.get("id").is_some() || tc.get("function").is_some() =>
                        {
                            self.infer_tool_call_index(
                                choice_idx,
                                pos,
                                non_empty_str(tc.get("id")),
                            )?
                        }
                        _ => u32_field(tc, "index").ok_or_else(|| {
                            ProtocolError::InvalidToolCall {
                                call_id: non_empty_str(tc.get("id"))
                                    .unwrap_or("unknown")
                                    .to_owned(),
                                reason: "missing or non-integer tool call index".into(),
                            }
                        })?,
                    };
                    let entry = self.tool_calls.entry((choice_idx, tc_idx)).or_default();
                    if let Some(id) = non_empty_str(tc.get("id")) {
                        if entry.id.is_empty() {
                            entry.id = id.to_owned();
                        } else if entry.id != id {
                            // Index-only fragments cannot disambiguate these calls.
                            return Err(ProtocolError::InvalidToolCall {
                                call_id: id.to_owned(),
                                reason: "tool call index changed identity within one choice".into(),
                            });
                        }
                    }
                    if let Some(func) = tc.get("function").and_then(Value::as_object) {
                        if let Some(name) = non_empty_str(func.get("name")) {
                            entry.name.push_str(name);
                        }
                        if let Some(args) = func.get("arguments").and_then(Value::as_str) {
                            entry.arguments.push_str(args);
                        }
                    }
                }
            }
        }
        if let Some(reason) = non_empty_str(choice.get("finish_reason")) {
            let entry = self.finish_reasons.entry(choice_idx).or_default();
            // Truncation (`length`/`content_filter`) is sticky per choice.
            if entry != "length" && entry != "content_filter" {
                *entry = reason.to_owned();
            }
        }
        Ok(())
    }

    /// Flushes any trailing line/event at transport EOF and finalizes the stream.
    pub fn finish(&mut self) -> Result<Vec<ModelChunk>, ProtocolError> {
        let mut out = Vec::new();
        if let Some(trailing) = self.decoder.finish()? {
            out.extend(self.push_sse_line(&trailing)?);
        }
        if !self.completed {
            out.extend(self.dispatch_pending_event()?);
        }
        if !self.completed {
            out.extend(self.finalize()?);
        }
        Ok(out)
    }

    /// Returns the latest observed usage, if any.
    pub fn usage(&self) -> Option<&UsageDelta> {
        self.usage.latest()
    }

    /// Consumes the parser and returns the final observed usage, if any.
    pub fn into_usage(self) -> Option<UsageDelta> {
        self.usage.into_usage()
    }

    /// Takes any privately accumulated `delta.reasoning_content` from the stream.
    /// Never emitted in public `ModelChunk::TextDelta` and always redacted in `Debug`.
    pub fn take_reasoning_content(&mut self) -> Option<String> {
        if self.reasoning_content.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.reasoning_content))
        }
    }

    fn infer_tool_call_index(
        &self,
        choice_idx: u32,
        pos: usize,
        id: Option<&str>,
    ) -> Result<u32, ProtocolError> {
        let range_err = || ProtocolError::InvalidToolCall {
            call_id: id.unwrap_or("unknown").into(),
            reason: "tool call index out of range".into(),
        };
        if let Some(cid) = id
            && let Some(&(_, idx)) = self
                .tool_calls
                .iter()
                .find(|((c, _), e)| *c == choice_idx && e.id == cid)
                .map(|(k, _)| k)
        {
            return Ok(idx);
        }
        let pos_u32 = u32::try_from(pos).map_err(|_| range_err())?;
        if let Some(cid) = id
            && self
                .tool_calls
                .get(&(choice_idx, pos_u32))
                .is_some_and(|e| !e.id.is_empty() && e.id != cid)
        {
            return self
                .tool_calls
                .keys()
                .filter(|(c, _)| *c == choice_idx)
                .map(|(_, i)| *i)
                .max()
                .and_then(|m| m.checked_add(1))
                .ok_or_else(range_err);
        }
        Ok(pos_u32)
    }

    fn finalize(&mut self) -> Result<Vec<ModelChunk>, ProtocolError> {
        self.completed = true;
        let pending = std::mem::take(&mut self.tool_calls);

        if !self.refusal.is_empty() {
            return Err(ProtocolError::Refusal(self.refusal.clone()));
        }
        // Any truncated choice poisons the turn so another choice's "stop" cannot mask it.
        if let Some(bad) = self
            .finish_reasons
            .values()
            .find(|r| matches!(r.as_str(), "length" | "content_filter"))
        {
            return Err(ProtocolError::Truncated {
                finish_reason: bad.clone(),
            });
        }
        if self.finish_reasons.is_empty() && !self.saw_done {
            return Err(ProtocolError::Truncated {
                finish_reason: "eof".into(),
            });
        }
        if !pending.is_empty()
            && let Some(other) = self
                .finish_reasons
                .values()
                .find(|r| !matches!(r.as_str(), "tool_calls" | "stop"))
        {
            return Err(ProtocolError::Truncated {
                finish_reason: other.clone(),
            });
        }

        let mut seen_ids = HashSet::with_capacity(pending.len());
        let mut chunks = Vec::with_capacity(pending.len() + 1);
        for ((choice_idx, tc_idx), tc) in pending {
            let id = tc.id.trim();
            if id.is_empty() {
                return Err(ProtocolError::InvalidToolCall {
                    call_id: format!("choice:{choice_idx}/index:{tc_idx}"),
                    reason: "missing tool call id".into(),
                });
            }
            if !seen_ids.insert(id.to_owned()) {
                return Err(ProtocolError::InvalidToolCall {
                    call_id: id.into(),
                    reason: "duplicate tool call id".into(),
                });
            }
            let name = tc.name.trim();
            if name.is_empty() {
                return Err(ProtocolError::InvalidToolCall {
                    call_id: id.into(),
                    reason: "missing tool call name".into(),
                });
            }
            let arguments: Value = serde_json::from_str(&tc.arguments).map_err(|err| {
                ProtocolError::InvalidToolCall {
                    call_id: id.into(),
                    reason: format!("invalid JSON arguments: {err}"),
                }
            })?;
            if !arguments.is_object() {
                return Err(ProtocolError::InvalidToolCall {
                    call_id: id.into(),
                    reason: "tool call arguments must be a JSON object".into(),
                });
            }
            chunks.push(ModelChunk::ToolCall(ToolProposal {
                call_id: id.into(),
                name: name.into(),
                arguments,
            }));
        }
        chunks.push(ModelChunk::Complete);
        Ok(chunks)
    }
}

fn u32_field(val: &Value, key: &str) -> Option<u32> {
    val.get(key)
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
}

pub(crate) fn non_empty_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Parses an OpenAI Chat Completions `usage` JSON object into [`UsageDelta`].
/// Preserves missing fields as `None` and never double-counts `reasoning_tokens`.
pub fn parse_openai_usage(raw: &Value) -> UsageDelta {
    let u = |ptrs: &[&str]| {
        ptrs.iter()
            .find_map(|p| raw.pointer(p).and_then(Value::as_u64))
    };
    let cache_hit = u(&["/prompt_cache_hit_tokens"]);
    let cache_miss = u(&["/prompt_cache_miss_tokens"]);
    let input_tokens =
        u(&["/prompt_tokens", "/input_tokens"]).or_else(|| match (cache_hit, cache_miss) {
            (Some(h), Some(m)) => Some(h.saturating_add(m)),
            _ => cache_hit.or(cache_miss),
        });
    let output_tokens = u(&["/completion_tokens", "/output_tokens"]);
    let cached_read_tokens = u(&[
        "/prompt_tokens_details/cached_tokens",
        "/input_tokens_details/cached_tokens",
        "/prompt_cache_hit_tokens",
        "/cached_tokens",
    ]);
    let reasoning_tokens = u(&[
        "/completion_tokens_details/reasoning_tokens",
        "/output_tokens_details/reasoning_tokens",
        "/reasoning_tokens",
    ]);
    let total_tokens = u(&["/total_tokens"]).or_else(|| {
        input_tokens
            .zip(output_tokens)
            .map(|(i, o)| i.saturating_add(o))
    });
    UsageDelta {
        input_tokens,
        output_tokens,
        cached_read_tokens,
        cache_write_tokens: None,
        reasoning_tokens,
        total_tokens,
    }
}
