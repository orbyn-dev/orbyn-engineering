//! Incremental UTF-8 safe SSE stream parser for the OpenAI Responses API.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use crate::model::ModelChunk;
use crate::tools::ToolProposal;

use super::{OpaqueContinuationItem, ResponsesError, ResponsesUsage, is_remote_hosted_tool_type};

#[derive(Debug, Default)]
struct FnCallState {
    item_id: String,
    call_id: String,
    name: String,
    arguments: String,
    arguments_done: bool,
    completed: bool,
}

#[derive(Debug)]
enum OutputItemState {
    Message,
    FunctionCall(FnCallState),
    OpaqueContinuation,
}

/// Incremental UTF-8 safe SSE parser correlating `(output_index, item_id, call_id)`.
#[derive(Debug, Default)]
pub struct ResponsesStreamParser {
    raw_buf: Vec<u8>,
    current_event: Option<String>,
    current_data: Vec<String>,
    items: BTreeMap<usize, OutputItemState>,
    item_id_to_index: HashMap<String, usize>,
    opaque_items: BTreeMap<usize, (String, Value)>,
    usage: Option<ResponsesUsage>,
    reported_model: Option<String>,
    reported_effort: Option<String>,
    terminal: bool,
}

impl ResponsesStreamParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<ModelChunk>, ResponsesError> {
        self.raw_buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(pos) = self.raw_buf.iter().position(|&b| b == b'\n') {
            let end = pos - usize::from(pos > 0 && self.raw_buf[pos - 1] == b'\r');
            let line = std::str::from_utf8(&self.raw_buf[..end])
                .map_err(|_| ResponsesError::InvalidUtf8)?
                .to_owned();
            self.raw_buf.drain(..=pos);
            self.process_line(&line, &mut out)?;
        }
        Ok(out)
    }

    pub fn finish(&mut self) -> Result<Vec<ModelChunk>, ResponsesError> {
        let mut out = if self.raw_buf.is_empty() {
            Vec::new()
        } else {
            self.feed(b"\n")?
        };
        if !self.current_data.is_empty() || self.current_event.is_some() {
            self.dispatch_frame(&mut out)?;
        }
        self.terminal
            .then_some(out)
            .ok_or(ResponsesError::UnexpectedEof)
    }

    pub fn usage(&self) -> Option<&ResponsesUsage> {
        self.usage.as_ref()
    }

    /// Only the completed response may report settings. Usage and deltas are
    /// not readback, and either field may be absent.
    pub fn reported_settings(&self) -> (Option<&str>, Option<&str>) {
        (
            self.reported_model.as_deref(),
            self.reported_effort.as_deref(),
        )
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal
    }

    pub fn take_continuation_items(
        &mut self,
        route: &str,
        model: &str,
    ) -> Vec<OpaqueContinuationItem> {
        std::mem::take(&mut self.opaque_items)
            .into_values()
            .map(|(ty, val)| OpaqueContinuationItem::new(route, model, ty, val))
            .collect()
    }

    fn process_line(
        &mut self,
        line: &str,
        out: &mut Vec<ModelChunk>,
    ) -> Result<(), ResponsesError> {
        if line.is_empty() {
            if !self.current_data.is_empty() || self.current_event.is_some() {
                self.dispatch_frame(out)?;
            }
        } else if let Some(rest) = line.strip_prefix("event:") {
            self.current_event = Some(rest.strip_prefix(' ').unwrap_or(rest).trim().to_owned());
        } else if let Some(rest) = line.strip_prefix("data:") {
            self.current_data
                .push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
        }
        Ok(())
    }

    fn dispatch_frame(&mut self, out: &mut Vec<ModelChunk>) -> Result<(), ResponsesError> {
        let header = self.current_event.take();
        let data = std::mem::take(&mut self.current_data).join("\n");
        let trimmed = data.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            return Ok(());
        }
        let p: Value = serde_json::from_str(trimmed).map_err(|e| malformed(e.to_string()))?;
        let ev = p
            .get("type")
            .and_then(Value::as_str)
            .or(header.as_deref())
            .ok_or_else(|| malformed("missing event type"))?;
        match ev {
            "response.output_item.added" => self.on_item_event(&p, false),
            "response.output_item.done" => self.on_item_event(&p, true),
            "response.output_text.delta" => self.on_text_delta(&p, out),
            "response.function_call_arguments.delta" => self.on_args(&p, false),
            "response.function_call_arguments.done" => self.on_args(&p, true),
            "response.completed" => self.on_completed(&p, out),
            "response.incomplete" | "response.failed" | "error" => {
                self.capture_usage(&p);
                self.terminal = true;
                match ev {
                    "response.incomplete" => Err(ResponsesError::ResponseIncomplete(
                        ptr_str(&p, "/response/incomplete_details/reason")
                            .unwrap_or("unknown")
                            .into(),
                    )),
                    "response.failed" => Err(ResponsesError::ResponseFailed(
                        ptr_str(&p, "/response/error/message")
                            .unwrap_or("response failed")
                            .into(),
                    )),
                    _ => Err(ResponsesError::StreamError(
                        ptr_str(&p, "/error/message")
                            .or_else(|| p.get("message").and_then(Value::as_str))
                            .unwrap_or("stream error")
                            .into(),
                    )),
                }
            }
            _ => Ok(()),
        }
    }

    fn on_item_event(&mut self, p: &Value, done: bool) -> Result<(), ResponsesError> {
        let idx = p
            .get("output_index")
            .and_then(Value::as_u64)
            .ok_or_else(|| malformed("missing output_index"))? as usize;
        let item_val = p.get("item").ok_or_else(|| malformed("missing item"))?;
        let item = item_val
            .as_object()
            .ok_or_else(|| malformed("item is not an object"))?;
        let ty = item
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| malformed("missing item.type"))?;
        if is_remote_hosted_tool_type(ty) {
            return Err(ResponsesError::RemoteHostedToolRejected(ty.to_owned()));
        }
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if !id.is_empty() {
            self.item_id_to_index.insert(id.clone(), idx);
        }
        match ty {
            "function_call" => {
                if !matches!(self.items.get(&idx), Some(OutputItemState::FunctionCall(_))) {
                    self.items
                        .insert(idx, OutputItemState::FunctionCall(FnCallState::default()));
                }
                if let Some(OutputItemState::FunctionCall(fc)) = self.items.get_mut(&idx) {
                    if !id.is_empty() {
                        if done && !fc.item_id.is_empty() && fc.item_id != id {
                            return Err(malformed(format!(
                                "mismatched item_id in output_item.done for output_index {idx}"
                            )));
                        }
                        fc.item_id = id;
                    }
                    if let Some(c) = item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        if done && !fc.call_id.is_empty() && fc.call_id != c {
                            return Err(malformed(format!(
                                "mismatched call_id in output_item.done for output_index {idx}"
                            )));
                        }
                        fc.call_id = c.to_owned();
                    }
                    if let Some(n) = item
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        fc.name = n.to_owned();
                    }
                    if let Some(a) = item.get("arguments").and_then(Value::as_str)
                        && (done || fc.arguments.is_empty())
                    {
                        fc.arguments = a.to_owned();
                        fc.arguments_done |= done;
                    }
                    fc.completed |= done;
                }
            }
            "reasoning" | "compaction" => {
                self.items.insert(idx, OutputItemState::OpaqueContinuation);
                if done {
                    self.opaque_items
                        .insert(idx, (ty.to_owned(), item_val.clone()));
                }
            }
            _ if !done => {
                self.items.insert(idx, OutputItemState::Message);
            }
            _ => {}
        }
        Ok(())
    }

    fn on_text_delta(&self, p: &Value, out: &mut Vec<ModelChunk>) -> Result<(), ResponsesError> {
        let opaque = p
            .get("output_index")
            .and_then(Value::as_u64)
            .is_some_and(|i| {
                matches!(
                    self.items.get(&(i as usize)),
                    Some(OutputItemState::OpaqueContinuation)
                )
            });
        if !opaque
            && let Some(d) = p.get("delta").and_then(Value::as_str)
            && !d.is_empty()
        {
            out.push(ModelChunk::TextDelta(d.to_owned()));
        }
        Ok(())
    }

    fn on_args(&mut self, p: &Value, done: bool) -> Result<(), ResponsesError> {
        let by_idx = p
            .get("output_index")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        let by_id = p
            .get("item_id")
            .and_then(Value::as_str)
            .and_then(|id| self.item_id_to_index.get(id).copied());
        let idx = match (by_idx, by_id) {
            (Some(i), Some(m)) if i != m => {
                return Err(malformed(format!(
                    "mismatched output_index ({i}) and item_id ({m})"
                )));
            }
            (Some(i), _) | (None, Some(i)) => i,
            (None, None) => return Err(malformed("missing output_index and known item_id")),
        };
        let Some(OutputItemState::FunctionCall(fc)) = self.items.get_mut(&idx) else {
            return Err(malformed(format!(
                "non-function item at output_index {idx}"
            )));
        };
        if done {
            if let Some(args) = p.get("arguments").and_then(Value::as_str) {
                fc.arguments = args.to_owned();
            }
            fc.arguments_done = true;
        } else {
            let delta = p
                .get("delta")
                .and_then(Value::as_str)
                .ok_or_else(|| malformed("missing arguments delta"))?;
            fc.arguments.push_str(delta);
        }
        Ok(())
    }

    fn on_completed(&mut self, p: &Value, out: &mut Vec<ModelChunk>) -> Result<(), ResponsesError> {
        self.capture_usage(p);
        if let Some(arr) = p.pointer("/response/output").and_then(Value::as_array) {
            for (idx, item) in arr.iter().enumerate() {
                let Some(ty) = item.get("type").and_then(Value::as_str) else {
                    continue;
                };
                if is_remote_hosted_tool_type(ty) {
                    return Err(ResponsesError::RemoteHostedToolRejected(ty.to_owned()));
                }
                if matches!(ty, "reasoning" | "compaction") {
                    self.opaque_items
                        .entry(idx)
                        .or_insert_with(|| (ty.to_owned(), item.clone()));
                }
            }
        }

        let mut proposals = Vec::new();
        let mut seen_call_ids = HashSet::new();
        for state in self.items.values() {
            let OutputItemState::FunctionCall(fc) = state else {
                continue;
            };
            let fail = |reason: String| ResponsesError::IncompleteToolArguments {
                item_id: fc.item_id.clone(),
                call_id: fc.call_id.clone(),
                reason,
            };
            if fc.call_id.trim().is_empty() || fc.name.trim().is_empty() {
                return Err(fail("missing call_id or tool name".into()));
            }
            if !seen_call_ids.insert(fc.call_id.clone()) {
                return Err(malformed(format!("duplicate call_id '{}'", fc.call_id)));
            }
            if !fc.arguments_done && !fc.completed {
                return Err(fail("arguments were never finalized".into()));
            }
            let arguments: Value = serde_json::from_str(&fc.arguments)
                .map_err(|e| fail(format!("invalid JSON: {e}")))?;
            if !arguments.is_object() {
                return Err(fail("arguments must be a JSON object".into()));
            }
            proposals.push(ToolProposal {
                call_id: fc.call_id.clone(),
                name: fc.name.clone(),
                arguments,
            });
        }
        if !self.terminal
            && p.pointer("/response/status")
                .is_none_or(|value| value == "completed")
        {
            let field = |path| {
                ptr_str(p, path)
                    .filter(|s| s.len() <= 256)
                    .map(str::to_owned)
            };
            self.reported_model = field("/response/model");
            self.reported_effort = field("/response/reasoning/effort");
        }
        out.extend(proposals.into_iter().map(ModelChunk::ToolCall));
        out.push(ModelChunk::Complete);
        self.terminal = true;
        Ok(())
    }

    fn capture_usage(&mut self, p: &Value) {
        if let Some(u) = p
            .pointer("/response/usage")
            .and_then(ResponsesUsage::from_value)
        {
            self.usage = Some(u);
        }
    }
}

fn malformed(msg: impl Into<String>) -> ResponsesError {
    ResponsesError::MalformedFrame(msg.into())
}

fn ptr_str<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}
