//! OpenCode `session.compaction.*` events mapped to the compaction rows Explain already reads.
//!
//! OpenCode reports the compaction call's own `text`, `model`, `cost` and `tokens`; it never
//! reports covered-history items or tokens. Those are left absent (the UI says "Not reported
//! by this provider"); `tokens`/`cost` are emitted only as clearly named summarization-call
//! usage, never as before/after or covered counts. The untyped `native` bag is ignored.

use serde_json::{Map, Value, json};

use orbyn_contracts::AgUiEvent;

use super::{MAX_PROGRESS_CHARS, OpenCodeMapper, capped_progress, field};
use crate::agents::driver::EngineEvent;

/// Provider failure text is UI-bound evidence, not a log dump; keep the display bounded.
const MAX_FAILURE_MESSAGE_CHARS: usize = 2048;

/// `reason` is typed `auto | manual` by OpenCode; a malformed/missing value falls back to
/// auto like the other host-family compaction mappers.
fn trigger(data: &Value) -> &'static str {
    match field(data, "reason") {
        Some("manual") => "manual",
        _ => "auto",
    }
}

fn push(events: &mut Vec<EngineEvent>, name: &str, value: Value) {
    events.push(
        AgUiEvent::Custom {
            name: name.to_owned(),
            value,
        }
        .into(),
    );
}

fn append_capped(target: &mut String, text: &str) {
    let used = target.chars().count();
    if used >= MAX_PROGRESS_CHARS {
        return;
    }
    target.extend(text.chars().take(MAX_PROGRESS_CHARS - used));
}

fn summarization_model(model: &Value) -> Option<String> {
    let id = field(model, "id")?.trim();
    if id.is_empty() {
        return None;
    }
    Some(
        match field(model, "providerID")
            .map(str::trim)
            .filter(|provider| !provider.is_empty())
        {
            Some(provider) => format!("{provider}/{id}"),
            None => id.to_owned(),
        },
    )
}

/// OpenCode's token shape, normalised and keyed by presence: a missing count is omitted, not
/// invented as zero. These are the summarization call's tokens, not covered-history tokens.
fn summarization_tokens(tokens: &Value) -> Option<Value> {
    let mut out = Map::new();
    let mut add = |key: &str, value: Option<&Value>| {
        if let Some(count) = value.and_then(Value::as_u64) {
            out.insert(key.to_owned(), json!(count));
        }
    };
    add("input", tokens.get("input"));
    add("output", tokens.get("output"));
    add("reasoning", tokens.get("reasoning"));
    let cache = tokens.get("cache");
    add("cacheRead", cache.and_then(|cache| cache.get("read")));
    add("cacheWrite", cache.and_then(|cache| cache.get("write")));
    (!out.is_empty()).then_some(Value::Object(out))
}

fn add_summarization(data: &Value, body: &mut Map<String, Value>) {
    if let Some(model) = data.get("model").and_then(summarization_model) {
        body.insert("summarizationModel".to_owned(), json!(model));
    }
    if let Some(tokens) = data.get("tokens").and_then(summarization_tokens) {
        body.insert("summarizationTokens".to_owned(), tokens);
    }
    if let Some(cost) = data.get("cost").and_then(Value::as_f64) {
        body.insert("summarizationCostUsd".to_owned(), json!(cost));
    }
}

pub(super) fn started(mapper: &mut OpenCodeMapper, data: &Value, events: &mut Vec<EngineEvent>) {
    mapper.compaction_delta.clear();
    push(
        events,
        "context.compacting",
        json!({ "trigger": trigger(data) }),
    );
}

/// Streamed summary text is only a safe preview fallback; it never becomes assistant text.
pub(super) fn delta(mapper: &mut OpenCodeMapper, data: &Value) {
    if let Some(text) = field(data, "text").filter(|text| !text.is_empty()) {
        append_capped(&mut mapper.compaction_delta, text);
    }
}

pub(super) fn ended(mapper: &mut OpenCodeMapper, data: &Value, events: &mut Vec<EngineEvent>) {
    let trigger = trigger(data);
    let ended_text = field(data, "text").map(str::trim).unwrap_or_default();
    let summary = if ended_text.is_empty() {
        mapper.compaction_delta.trim().to_owned()
    } else {
        ended_text.to_owned()
    };
    let mut body = Map::new();
    body.insert("trigger".to_owned(), json!(trigger));
    if !summary.is_empty() {
        body.insert("summary".to_owned(), json!(capped_progress(&summary)));
    }
    add_summarization(data, &mut body);
    mapper.compaction_delta.clear();
    push(events, "context.compacted", Value::Object(body));
}

pub(super) fn failed(mapper: &mut OpenCodeMapper, data: &Value, events: &mut Vec<EngineEvent>) {
    let message = data
        .get("error")
        .and_then(|error| {
            field(error, "message")
                .or_else(|| error.as_str())
                .or_else(|| field(error, "type"))
        })
        .or_else(|| field(data, "message"))
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .unwrap_or("OpenCode compaction failed.");
    let message: String = message.chars().take(MAX_FAILURE_MESSAGE_CHARS).collect();
    let mut body = Map::new();
    body.insert("trigger".to_owned(), json!(trigger(data)));
    body.insert("cancelled".to_owned(), json!(false));
    body.insert("message".to_owned(), json!(message));
    add_summarization(data, &mut body);
    mapper.compaction_delta.clear();
    push(events, "context.compaction_failed", Value::Object(body));
}
