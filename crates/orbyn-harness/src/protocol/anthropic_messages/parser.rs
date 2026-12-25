//! Incremental SSE stream parser for native Anthropic Messages responses.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde_json::{Value, json};

use super::AnthropicSignedBlock;
use crate::model::ModelChunk;
use crate::protocol::{ProtocolError, SseLineDecoder, UsageDelta};
use crate::tools::ToolProposal;

#[derive(Clone, Debug)]
struct ToolUseState {
    id: String,
    name: String,
    initial_input: Option<Value>,
    partial_json: String,
    stopped: bool,
}

#[derive(Clone)]
enum BlockState {
    Text,
    ToolUse(ToolUseState),
    Thinking { thinking: String, signature: String },
    RedactedThinking { data: String },
    Other,
}

impl fmt::Debug for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text => f.write_str("Text"),
            Self::ToolUse(tu) => f.debug_tuple("ToolUse").field(tu).finish(),
            Self::Thinking { .. } => f
                .debug_struct("Thinking")
                .field("thinking", &"[REDACTED]")
                .field("signature", &"[REDACTED]")
                .finish(),
            Self::RedactedThinking { .. } => f
                .debug_struct("RedactedThinking")
                .field("data", &"[REDACTED]")
                .finish(),
            Self::Other => f.write_str("Other"),
        }
    }
}

/// Incremental parser for native Anthropic Messages SSE streams.
#[derive(Clone, Default)]
pub struct AnthropicMessagesStreamParser {
    decoder: SseLineDecoder,
    pending_event: Option<String>,
    pending_data: Vec<String>,
    blocks: BTreeMap<u32, BlockState>,
    captured_signed: Vec<(String, Value)>,
    usage: Option<UsageDelta>,
    stop_reason: Option<String>,
    saw_message_stop: bool,
    completed: bool,
}

impl fmt::Debug for AnthropicMessagesStreamParser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicMessagesStreamParser")
            .field("blocks", &self.blocks)
            .field("captured_signed_count", &self.captured_signed.len())
            .field("captured_signed", &"[REDACTED]")
            .field("usage", &self.usage)
            .field("stop_reason", &self.stop_reason)
            .field("saw_message_stop", &self.saw_message_stop)
            .field("completed", &self.completed)
            .finish()
    }
}

impl AnthropicMessagesStreamParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> Result<Vec<ModelChunk>, ProtocolError> {
        let mut out = Vec::new();
        for line in self.decoder.push(bytes)? {
            out.extend(self.push_sse_line(&line)?);
        }
        Ok(out)
    }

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
        if let Some(raw) = line.strip_prefix("event:") {
            self.pending_event = Some(raw.strip_prefix(' ').unwrap_or(raw).trim().to_owned());
        } else if let Some(raw) = line.strip_prefix("data:") {
            self.pending_data
                .push(raw.strip_prefix(' ').unwrap_or(raw).to_owned());
        }
        Ok(Vec::new())
    }

    fn dispatch_pending_event(&mut self) -> Result<Vec<ModelChunk>, ProtocolError> {
        let event_name = self.pending_event.take();
        if self.pending_data.is_empty() {
            return Ok(Vec::new());
        }
        let joined = std::mem::take(&mut self.pending_data).join("\n");
        let payload = joined.trim();
        if payload.is_empty() {
            return Ok(Vec::new());
        }
        let frame: Value = serde_json::from_str(payload)
            .map_err(|err| ProtocolError::InvalidJson(err.to_string()))?;
        let kind = frame
            .get("type")
            .and_then(Value::as_str)
            .or(event_name.as_deref())
            .unwrap_or("");
        match kind {
            "error" => {
                self.completed = true;
                self.captured_signed.clear();
                let msg = frame
                    .pointer("/error/message")
                    .or_else(|| frame.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("upstream anthropic stream error");
                Err(ProtocolError::ProviderError(msg.to_owned()))
            }
            "message_start" => {
                if let Some(u) = frame.pointer("/message/usage").filter(|v| v.is_object()) {
                    self.observe_usage(parse_anthropic_usage(u));
                }
                Ok(Vec::new())
            }
            "content_block_start" => self.handle_block_start(&frame),
            "content_block_delta" => self.handle_block_delta(&frame),
            "content_block_stop" => self.handle_block_stop(&frame),
            "message_delta" => {
                if let Some(r) = non_empty_str(frame.pointer("/delta/stop_reason")) {
                    self.stop_reason = Some(r.to_owned());
                }
                if let Some(u) = frame.get("usage").filter(|v| v.is_object()) {
                    self.observe_usage(parse_anthropic_usage(u));
                }
                Ok(Vec::new())
            }
            "message_stop" => {
                self.saw_message_stop = true;
                self.finalize()
            }
            _ => Ok(Vec::new()),
        }
    }

    fn handle_block_start(&mut self, frame: &Value) -> Result<Vec<ModelChunk>, ProtocolError> {
        let idx = require_index(frame, "content_block_start")?;
        let block = require_obj(frame, "content_block", "content_block_start")?;
        let mut chunks = Vec::new();
        let state = match block.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                if let Some(t) = non_empty_str(block.get("text")) {
                    chunks.push(ModelChunk::TextDelta(t.to_owned()));
                }
                BlockState::Text
            }
            "tool_use" => BlockState::ToolUse(ToolUseState {
                id: str_field(block.get("id")),
                name: str_field(block.get("name")),
                initial_input: block.get("input").filter(|v| v.is_object()).cloned(),
                partial_json: String::new(),
                stopped: false,
            }),
            "thinking" => BlockState::Thinking {
                thinking: str_field(block.get("thinking")),
                signature: str_field(block.get("signature")),
            },
            "redacted_thinking" => BlockState::RedactedThinking {
                data: str_field(block.get("data")),
            },
            _ => BlockState::Other,
        };
        self.blocks.insert(idx, state);
        Ok(chunks)
    }

    fn handle_block_delta(&mut self, frame: &Value) -> Result<Vec<ModelChunk>, ProtocolError> {
        let idx = require_index(frame, "content_block_delta")?;
        let delta = require_obj(frame, "delta", "content_block_delta")?;
        let dtype = delta.get("type").and_then(Value::as_str).unwrap_or("");
        let mut chunks = Vec::new();
        if let Some(block) = self.blocks.get_mut(&idx) {
            match (block, dtype) {
                (BlockState::Text, "text_delta") => {
                    if let Some(t) = non_empty_str(delta.get("text")) {
                        chunks.push(ModelChunk::TextDelta(t.to_owned()));
                    }
                }
                (BlockState::ToolUse(tu), "input_json_delta") => {
                    if tu.stopped {
                        let call_id = if tu.id.trim().is_empty() {
                            format!("index:{idx}")
                        } else {
                            tu.id.clone()
                        };
                        return Err(ProtocolError::InvalidToolCall {
                            call_id,
                            reason: "received input_json_delta after content_block_stop".into(),
                        });
                    }
                    if let Some(p) = delta.get("partial_json").and_then(Value::as_str) {
                        tu.partial_json.push_str(p);
                    }
                }
                (BlockState::Thinking { thinking, .. }, "thinking_delta") => {
                    if let Some(p) = delta.get("thinking").and_then(Value::as_str) {
                        thinking.push_str(p);
                    }
                }
                (BlockState::Thinking { signature, .. }, "signature_delta") => {
                    if let Some(p) = delta.get("signature").and_then(Value::as_str) {
                        signature.push_str(p);
                    }
                }
                _ => {}
            }
        }
        Ok(chunks)
    }

    fn handle_block_stop(&mut self, frame: &Value) -> Result<Vec<ModelChunk>, ProtocolError> {
        let idx = require_index(frame, "content_block_stop")?;
        if let Some(block) = self.blocks.get_mut(&idx) {
            match block {
                BlockState::ToolUse(tu) => tu.stopped = true,
                BlockState::Thinking {
                    thinking,
                    signature,
                } if !signature.is_empty() => {
                    self.captured_signed.push((
                        "thinking".into(),
                        json!({"type": "thinking", "thinking": thinking, "signature": signature}),
                    ));
                }
                BlockState::RedactedThinking { data } if !data.is_empty() => {
                    self.captured_signed.push((
                        "redacted_thinking".into(),
                        json!({"type": "redacted_thinking", "data": data}),
                    ));
                }
                _ => {}
            }
        }
        Ok(Vec::new())
    }

    fn observe_usage(&mut self, delta: UsageDelta) {
        if delta.is_empty() {
            return;
        }
        self.usage = Some(match self.usage.take() {
            Some(base) => merge_usage_deltas(base, delta),
            None => with_computed_total(delta),
        });
    }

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

    pub fn usage(&self) -> Option<&UsageDelta> {
        self.usage.as_ref()
    }

    pub fn into_usage(self) -> Option<UsageDelta> {
        self.usage
    }

    pub fn take_signed_blocks(&mut self, route: &str, model: &str) -> Vec<AnthropicSignedBlock> {
        std::mem::take(&mut self.captured_signed)
            .into_iter()
            .map(|(ty, payload)| AnthropicSignedBlock::new(route, model, ty, payload))
            .collect()
    }

    fn fail_finalize<T>(&mut self, err: ProtocolError) -> Result<T, ProtocolError> {
        self.captured_signed.clear();
        Err(err)
    }

    fn finalize(&mut self) -> Result<Vec<ModelChunk>, ProtocolError> {
        self.completed = true;
        let blocks = std::mem::take(&mut self.blocks);
        let trunc = |r: &str| ProtocolError::Truncated {
            finish_reason: r.into(),
        };
        match self.stop_reason.as_deref() {
            Some("refusal") => {
                return self.fail_finalize(ProtocolError::Refusal(
                    "anthropic model refused response".into(),
                ));
            }
            Some("max_tokens") => return self.fail_finalize(trunc("max_tokens")),
            _ if !self.saw_message_stop => return self.fail_finalize(trunc("eof")),
            Some(r) if !matches!(r, "end_turn" | "tool_use" | "stop_sequence") => {
                return self.fail_finalize(trunc(r));
            }
            _ => {}
        }

        let tools: Vec<(u32, ToolUseState)> = blocks
            .into_iter()
            .filter_map(|(idx, st)| match st {
                BlockState::ToolUse(tu) => Some((idx, tu)),
                _ => None,
            })
            .collect();
        if !tools.is_empty() && self.stop_reason.is_none() {
            return self.fail_finalize(trunc("missing_stop_reason"));
        }

        let mut seen = HashSet::with_capacity(tools.len());
        let mut chunks = Vec::with_capacity(tools.len() + 1);
        for (idx, tu) in tools {
            match validate_tool_block(idx, tu, &mut seen) {
                Ok(prop) => chunks.push(ModelChunk::ToolCall(prop)),
                Err(err) => return self.fail_finalize(err),
            }
        }
        chunks.push(ModelChunk::Complete);
        Ok(chunks)
    }
}

fn validate_tool_block(
    idx: u32,
    tu: ToolUseState,
    seen: &mut HashSet<String>,
) -> Result<ToolProposal, ProtocolError> {
    let invalid = |id: &str, reason: &str| ProtocolError::InvalidToolCall {
        call_id: id.into(),
        reason: reason.into(),
    };
    let id = tu.id.trim();
    if id.is_empty() {
        return Err(invalid(&format!("index:{idx}"), "missing tool call id"));
    }
    if !tu.stopped {
        return Err(invalid(id, "tool_use block was not closed"));
    }
    if !seen.insert(id.to_owned()) {
        return Err(invalid(id, "duplicate tool call id"));
    }
    let name = tu.name.trim();
    if name.is_empty() {
        return Err(invalid(id, "missing tool call name"));
    }
    let arguments = if tu.partial_json.trim().is_empty() {
        tu.initial_input
            .ok_or_else(|| invalid(id, "missing tool call input JSON"))?
    } else {
        serde_json::from_str::<Value>(&tu.partial_json)
            .map_err(|e| invalid(id, &format!("invalid JSON arguments: {e}")))?
    };
    if !arguments.is_object() {
        return Err(invalid(id, "tool call arguments must be a JSON object"));
    }
    Ok(ToolProposal {
        call_id: id.into(),
        name: name.into(),
        arguments,
    })
}

/// Parses an Anthropic `usage` JSON object into [`UsageDelta`], accounting for
/// `cache_creation_input_tokens` and `cache_read_input_tokens` separately.
pub fn parse_anthropic_usage(raw: &Value) -> UsageDelta {
    let f = |k: &str| raw.get(k).and_then(Value::as_u64);
    with_computed_total(UsageDelta {
        input_tokens: f("input_tokens"),
        output_tokens: f("output_tokens"),
        cached_read_tokens: f("cache_read_input_tokens"),
        cache_write_tokens: f("cache_creation_input_tokens"),
        reasoning_tokens: None,
        total_tokens: None,
    })
}

fn merge_usage_deltas(base: UsageDelta, delta: UsageDelta) -> UsageDelta {
    with_computed_total(UsageDelta {
        input_tokens: delta.input_tokens.or(base.input_tokens),
        output_tokens: delta.output_tokens.or(base.output_tokens),
        cached_read_tokens: delta.cached_read_tokens.or(base.cached_read_tokens),
        cache_write_tokens: delta.cache_write_tokens.or(base.cache_write_tokens),
        reasoning_tokens: delta.reasoning_tokens.or(base.reasoning_tokens),
        total_tokens: None,
    })
}

fn with_computed_total(mut u: UsageDelta) -> UsageDelta {
    u.total_tokens = u.input_tokens.zip(u.output_tokens).map(|(i, o)| {
        i.saturating_add(u.cached_read_tokens.unwrap_or(0))
            .saturating_add(u.cache_write_tokens.unwrap_or(0))
            .saturating_add(o)
    });
    u
}

fn require_index(frame: &Value, ctx: &str) -> Result<u32, ProtocolError> {
    frame
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ProtocolError::InvalidJson(format!("{ctx} missing index")))
}

fn require_obj<'a>(
    frame: &'a Value,
    key: &str,
    ctx: &str,
) -> Result<&'a serde_json::Map<String, Value>, ProtocolError> {
    frame
        .get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| ProtocolError::InvalidJson(format!("{ctx} missing {key}")))
}

fn str_field(val: Option<&Value>) -> String {
    val.and_then(Value::as_str).unwrap_or("").to_owned()
}

fn non_empty_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str).filter(|s| !s.is_empty())
}
