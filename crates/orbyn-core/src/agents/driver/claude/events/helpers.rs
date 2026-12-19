use orbyn_contracts::ThreadUsage;
use serde_json::Value;

use super::text_of;
use crate::agents::driver::EngineEvent;

pub(super) fn token_sum(usage: &Value) -> u64 {
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    count("input_tokens")
        + count("output_tokens")
        + count("cache_read_input_tokens")
        + count("cache_creation_input_tokens")
}

pub(super) fn usage_event(usage: &Value, context_window: Option<u64>) -> EngineEvent {
    EngineEvent::Usage(ThreadUsage {
        total_tokens: Some(token_sum(usage)),
        context_window,
        raw: usage.clone(),
    })
}

pub(super) fn session(frame: &Value) -> Vec<EngineEvent> {
    text_of(frame, "session_id")
        .map(EngineEvent::Session)
        .into_iter()
        .collect()
}
