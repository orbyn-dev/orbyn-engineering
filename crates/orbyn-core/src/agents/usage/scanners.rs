use std::collections::HashMap;
use std::io::BufRead;

use serde_json::Value;

use super::{FileTotals, STANDARD_TIER, Tokens, tier_of};

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn day_of(entry: &Value) -> String {
    entry
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|stamp| stamp.get(..10))
        .unwrap_or("unknown")
        .to_owned()
}

/// Claude writes a message repeatedly as it streams, so the last line of each
/// message stands. Input and cache counts are already separate. Fast mode is
/// `speed: fast`; otherwise the `service_tier` names the tier.
pub fn scan_claude(reader: impl BufRead) -> FileTotals {
    let mut messages: HashMap<String, (String, String, String, Tokens)> = HashMap::new();
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(message) = entry.get("message") else {
            continue;
        };
        let Some(usage) = message.get("usage") else {
            continue;
        };
        let Some(id) = message.get("id").and_then(Value::as_str) else {
            continue;
        };
        let model = message
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned();
        let tier = if usage.get("speed").and_then(Value::as_str) == Some("fast") {
            "fast".to_owned()
        } else {
            tier_of(usage.get("service_tier").and_then(Value::as_str))
        };
        messages.insert(
            id.to_owned(),
            (
                day_of(&entry),
                model,
                tier,
                Tokens {
                    input: number(usage, "input_tokens"),
                    output: number(usage, "output_tokens"),
                    cache_read: number(usage, "cache_read_input_tokens"),
                    cache_write: number(usage, "cache_creation_input_tokens"),
                },
            ),
        );
    }
    let mut totals = FileTotals::new();
    for (day, model, tier, tokens) in messages.into_values() {
        totals.entry((day, model, tier)).or_default().add(tokens);
    }
    totals
}

/// Codex logs a running total with each turn, and repeats it unchanged. Its input
/// count includes cached input, so that part is moved out. A turn context's
/// `service_tier` names the tier of the turns after it.
pub fn scan_codex(reader: impl BufRead) -> FileTotals {
    let mut totals = FileTotals::new();
    let mut model = "unknown".to_owned();
    let mut tier = STANDARD_TIER.to_owned();
    let mut last_total = None;
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("token_count") && !line.contains("turn_context") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let payload = entry.get("payload").unwrap_or(&Value::Null);
        if entry.get("type").and_then(Value::as_str) == Some("turn_context") {
            if let Some(name) = payload.get("model").and_then(Value::as_str) {
                model = name.to_owned();
            }
            tier = tier_of(payload.get("service_tier").and_then(Value::as_str));
            continue;
        }
        if payload.get("type").and_then(Value::as_str) != Some("token_count") {
            continue;
        }
        let Some(info) = payload.get("info").filter(|info| !info.is_null()) else {
            continue;
        };
        let total = info
            .pointer("/total_token_usage/total_tokens")
            .and_then(Value::as_u64);
        if total == last_total {
            continue;
        }
        last_total = total;
        let Some(last) = info.get("last_token_usage") else {
            continue;
        };
        let cached = number(last, "cached_input_tokens");
        totals
            .entry((day_of(&entry), model.clone(), tier.clone()))
            .or_default()
            .add(Tokens {
                input: number(last, "input_tokens").saturating_sub(cached),
                output: number(last, "output_tokens"),
                cache_read: cached,
                cache_write: number(last, "cache_write_input_tokens"),
            });
    }
    totals
}

/// One inference from a Muse session log: its identity, day, model and tokens.
pub(super) type Inference = (String, String, String, Tokens);

/// One inference with optional provider-reported USD cost (`usage.cost.total`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CostedInference {
    pub(super) key: String,
    pub(super) day: String,
    pub(super) model: String,
    pub(super) tokens: Tokens,
    pub(super) reported_cost: Option<f64>,
}

/// Muse records each finished inference as a `runtime.session` event whose
/// counters are inclusive: the cached part is already inside `input_tokens` and
/// reasoning is already inside `output_tokens`. A runtime envelope can be copied
/// into another session's log, so each inference keeps the id that identifies the
/// inference (`source_run_record_id`, else its own `id`) and is counted once over
/// the whole history. The record shape is the one T3's
/// `packages/provider-muse/src/server/usage.ts` reads (MIT, commit 9168ca73d),
/// including its field precedence and its rejection of unsupported schemas.
pub fn scan_muse(reader: impl BufRead) -> Vec<Inference> {
    let mut rows = Vec::new();
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("model_completed") && !line.contains("automated_review_completed") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(row) = muse_row(&entry) {
            rows.push(row);
        }
    }
    rows
}

/// A non-empty string field, for records whose identifiers cannot be blank.
fn text(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn muse_row(entry: &Value) -> Option<Inference> {
    if number(entry, "schema_version") != 1
        || entry.get("record_type").and_then(Value::as_str) != Some("event")
        || entry.get("payload_type").and_then(Value::as_str) != Some("runtime.session")
        || !matches!(number(entry, "payload_schema_version"), 1 | 3)
    {
        return None;
    }
    let id = text(entry.get("id"))?;
    let stream = entry.get("stream")?;
    if stream.get("kind").and_then(Value::as_str) != Some("session")
        || text(stream.get("id")).is_none()
    {
        return None;
    }
    let day = day_of_micros(entry.get("recorded_at").and_then(Value::as_u64)?)?;
    let event = entry.pointer("/payload/event")?;
    if !matches!(
        event.get("kind").and_then(Value::as_str),
        Some("model_completed" | "automated_review_completed")
    ) {
        return None;
    }
    let model = match event.get("model")? {
        Value::String(name) if !name.is_empty() => name.clone(),
        model => text(model.get("model_id"))?.to_owned(),
    };
    let usage = event.get("usage")?;
    let input = number(usage, "input_tokens");
    let cache_read = ["cache_read_tokens", "cached_input_tokens", "cached_tokens"]
        .into_iter()
        .find_map(|key| usage.get(key).and_then(Value::as_u64))
        .unwrap_or(0)
        .min(input);
    let cache_write = number(usage, "cache_write_tokens").min(input - cache_read);
    let output = number(usage, "output_tokens");
    // A record without tokens proves no spend, so it is not counted at all.
    if input + output == 0 {
        return None;
    }
    let key = entry
        .pointer("/payload/source_run_record_id")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .unwrap_or(id);
    Some((
        key.to_owned(),
        day,
        model,
        Tokens {
            input: input - cache_read - cache_write,
            output,
            cache_read,
            cache_write,
        },
    ))
}

/// Pi writes JSONL session files where assistant messages, tool results,
/// standalone `usage` entries, `compaction`, and `branch_summary` entries can
/// carry token counts and optional `usage.cost.total`. Forked session files
/// copy parent entries with the same `entry.id`, so each inference uses the
/// composite dedupe key `["pi", id, timestamp, model]` and is counted once
/// across the scanned history.
pub fn scan_pi(reader: impl BufRead) -> Vec<Inference> {
    scan_pi_records_with_stem(reader, "pi")
        .into_iter()
        .map(|row| (row.key, row.day, row.model, row.tokens))
        .collect()
}

pub(super) fn scan_pi_records_with_stem(reader: impl BufRead, stem: &str) -> Vec<CostedInference> {
    let mut rows = Vec::new();
    for (line_idx, line) in reader.lines().map_while(Result::ok).enumerate() {
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(row) = pi_record(&entry, stem, line_idx) {
            rows.push(row);
        }
    }
    rows
}

fn first_number(value: &Value, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|key| value.get(key).and_then(Value::as_u64))
        .unwrap_or(0)
}

fn trimmed_text(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn pi_model(source: &Value, fallback: &str) -> String {
    let rate_model = trimmed_text(source.get("responseModel"))
        .or_else(|| trimmed_text(source.get("model")))
        .or_else(|| trimmed_text(source.pointer("/model/id")));
    let provider = trimmed_text(source.get("provider"));
    match (provider, rate_model) {
        (Some(provider), Some(rate_model)) => {
            if rate_model
                .strip_prefix(provider)
                .is_some_and(|rest| rest.starts_with('/'))
            {
                rate_model.to_owned()
            } else {
                format!("{provider}/{rate_model}")
            }
        }
        (None, Some(rate_model)) => rate_model.to_owned(),
        (_, None) => fallback.to_owned(),
    }
}

fn pi_record(entry: &Value, stem: &str, line_idx: usize) -> Option<CostedInference> {
    let (source, fallback_model) = match entry.get("type").and_then(Value::as_str)? {
        "message" => {
            let message = entry.get("message")?;
            match message.get("role").and_then(Value::as_str)? {
                "assistant" => (message, "unknown"),
                "toolResult" => (message, "Tools/summaries"),
                _ => return None,
            }
        }
        "usage" => (entry, "unknown"),
        "compaction" | "branch_summary" => (entry, "Tools/summaries"),
        _ => return None,
    };
    let usage = source.get("usage")?;
    let tokens = Tokens {
        input: first_number(usage, &["input", "inputTokens", "input_tokens"]),
        output: first_number(usage, &["output", "outputTokens", "output_tokens"]),
        cache_read: first_number(
            usage,
            &[
                "cacheRead",
                "cacheReadTokens",
                "cachedInputTokens",
                "cache_read_input_tokens",
            ],
        ),
        cache_write: first_number(
            usage,
            &[
                "cacheWrite",
                "cacheWriteTokens",
                "cache_creation_input_tokens",
            ],
        ),
    };
    let reported_cost = usage
        .pointer("/cost/total")
        .and_then(Value::as_f64)
        .filter(|cost| cost.is_finite() && *cost > 0.0);
    if tokens.total() == 0 && reported_cost.is_none() {
        return None;
    }
    let model = pi_model(source, fallback_model);
    let timestamp = entry
        .get("timestamp")
        .or_else(|| source.get("timestamp"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let day = timestamp
        .get(..10)
        .filter(|day| day.len() == 10)
        .unwrap_or("unknown")
        .to_owned();
    let fallback_id;
    let id = match text(entry.get("id")) {
        Some(id) => id,
        None => {
            fallback_id = format!("{stem}:{line_idx}");
            fallback_id.as_str()
        }
    };
    let key = serde_json::to_string(&["pi", id, timestamp, &model])
        .unwrap_or_else(|_| format!("pi:{id}:{timestamp}:{model}"));
    Some(CostedInference {
        key,
        day,
        model,
        tokens,
        reported_cost,
    })
}

/// Muse's `recorded_at` is microseconds from the Unix epoch. A value that names
/// no day is dropped rather than counted on a made-up one.
pub(super) fn day_of_micros(micros: u64) -> Option<String> {
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    Some(at.date().to_string())
}
