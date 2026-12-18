//! Order 3 Slice 3: compaction-call usage reported by the provider (OpenCode summarization
//! fields). Only provider-reported tokens/cost are written; nothing is estimated and DeepSeek's
//! `coveredTokens` shadow estimate is never read here. The request key is stable per engine,
//! session and compaction event sequence, so a replay is idempotent.

use orbyn_contracts::Thread;
use serde_json::{Value, json};

use crate::error::Result;
use crate::store::{NewUsageRequest, Store};
use crate::util::now;

/// History engines whose local scanner already counts compaction calls; a live row is marked
/// with the existing `included_in_history` overlap so the report counts one, never two.
fn overlap_for(family: &str) -> &'static str {
    if matches!(family, "opencode" | "pi") {
        "included_in_history"
    } else {
        "none"
    }
}

/// Record one live compaction-call usage row when the provider reported summarization usage.
/// Returns `Ok(true)` when a new row was stored, `Ok(false)` when nothing was reported or the
/// same request key already exists.
pub(crate) fn record_compaction_usage(
    store: &Store,
    thread: &Thread,
    run_id: &str,
    engine: &str,
    family: &str,
    event_seq: i64,
    value: &Value,
) -> Result<bool> {
    let tokens = value.get("summarizationTokens");
    let cost = value
        .get("summarizationCostUsd")
        .and_then(Value::as_f64)
        .filter(|cost| cost.is_finite() && *cost >= 0.0);
    if tokens.is_none() && cost.is_none() {
        return Ok(false);
    }
    let count = |key: &str| {
        tokens
            .and_then(|tokens| tokens.get(key))
            .and_then(Value::as_u64)
    };
    let input = count("input");
    let output = count("output");
    let reasoning = count("reasoning");
    let cache_read = count("cacheRead");
    let cache_write = count("cacheWrite");
    let reported = [input, output, reasoning, cache_read, cache_write]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let total_tokens = (!reported.is_empty()).then(|| reported.iter().sum::<u64>());
    let model = value
        .get("summarizationModel")
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty())
        .map(str::to_owned);
    let session = store
        .run_usage_session(run_id)
        .ok()
        .flatten()
        .or_else(|| store.engine_session(&thread.id).ok().flatten());
    let request_key = format!(
        "compaction:{engine}:{}:{event_seq}",
        session.as_deref().unwrap_or("no-session")
    );
    let at = now();
    let day: String = at.chars().take(10).collect();
    let bot = store
        .crew_task_for_worker(&thread.id)
        .ok()
        .flatten()
        .map(|(_, run)| run.member);
    let raw = json!({
        "summarizationModel": model,
        "summarizationTokens": tokens,
        "summarizationCostUsd": cost,
    });
    let row = NewUsageRequest {
        request_key,
        workspace: Some(thread.project_id.clone()),
        account: engine.to_owned(),
        harness: family.to_owned(),
        backend: None,
        endpoint: None,
        runtime_version: None,
        session,
        run: Some(run_id.to_owned()),
        bot,
        attempt: 0,
        request_id: None,
        sequence: u32::try_from(event_seq).unwrap_or(u32::MAX),
        at,
        day,
        evidence: "provider_response".into(),
        activity: "compaction".into(),
        operation: "billable".into(),
        model,
        tier: "unknown".into(),
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        prompt_tokens: None,
        reasoning_tokens: reasoning,
        reasoning_in_output: false,
        total_tokens,
        semantics: "increment".into(),
        replaces_key: None,
        reported_cost: cost,
        reported_currency: cost.map(|_| "USD".into()),
        parent_key: None,
        overlap: overlap_for(family).into(),
        raw_usage: Some(raw.to_string()),
    };
    store.record_usage_request(&row)
}
