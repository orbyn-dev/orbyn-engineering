use orbyn_contracts::ThreadUsage;
use serde_json::{Value, json};

/// Per-turn billable token usage recorded in a DSH durable session log row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TurnUsage {
    pub seq: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: u64,
    pub model: Option<String>,
}

impl TurnUsage {
    pub(crate) fn to_thread_usage(&self, session_id: &str) -> ThreadUsage {
        self.to_thread_usage_with_summary(Some(session_id), false)
    }

    pub(crate) fn to_run_summary_usage(&self) -> ThreadUsage {
        self.to_thread_usage_with_summary(None, true)
    }

    fn to_thread_usage_with_summary(
        &self,
        session_id: Option<&str>,
        run_summary_only: bool,
    ) -> ThreadUsage {
        let mut raw = serde_json::Map::new();
        raw.insert("inputTokens".into(), json!(self.input_tokens));
        raw.insert("outputTokens".into(), json!(self.output_tokens));
        raw.insert("totalTokens".into(), json!(self.total_tokens));
        raw.insert("tokens".into(), json!(self.total_tokens));
        raw.insert("inputAccounting".into(), json!("disjoint"));
        if let Some(session_id) = session_id
            && !run_summary_only
        {
            raw.insert(
                "requestId".into(),
                json!(format!("dsh:{session_id}:{}", self.seq)),
            );
        }
        if let Some(read) = self.cache_read_tokens {
            raw.insert("cacheReadTokens".into(), json!(read));
        }
        if let Some(write) = self.cache_write_tokens {
            raw.insert("cacheWriteTokens".into(), json!(write));
        }
        if let Some(reasoning) = self.reasoning_tokens {
            raw.insert("reasoningTokens".into(), json!(reasoning));
        }
        if let Some(model) = &self.model {
            raw.insert("model".into(), json!(model));
        }
        if run_summary_only {
            raw.insert("runSummaryOnly".into(), json!(true));
        }
        ThreadUsage {
            total_tokens: Some(self.total_tokens),
            context_window: None,
            raw: Value::Object(raw),
        }
    }

    pub(crate) fn sum(usages: &[Self]) -> Option<Self> {
        let first = usages.first()?;
        let mut out = first.clone();
        for item in &usages[1..] {
            out.seq = out.seq.max(item.seq);
            out.input_tokens = out.input_tokens.saturating_add(item.input_tokens);
            out.output_tokens = out.output_tokens.saturating_add(item.output_tokens);
            out.total_tokens = out.total_tokens.saturating_add(item.total_tokens);
            out.cache_read_tokens = match (out.cache_read_tokens, item.cache_read_tokens) {
                (Some(a), Some(b)) => Some(a.saturating_add(b)),
                (a, b) => a.or(b),
            };
            out.cache_write_tokens = match (out.cache_write_tokens, item.cache_write_tokens) {
                (Some(a), Some(b)) => Some(a.saturating_add(b)),
                (a, b) => a.or(b),
            };
            out.reasoning_tokens = match (out.reasoning_tokens, item.reasoning_tokens) {
                (Some(a), Some(b)) => Some(a.saturating_add(b)),
                (a, b) => a.or(b),
            };
            if item.model.is_some() {
                out.model = item.model.clone();
            }
        }
        Some(out)
    }
}

fn usage_count(usage: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| usage.get(*key).and_then(Value::as_u64))
}

pub(super) fn turn_usage(row: &Value, seq: Option<u64>) -> Option<TurnUsage> {
    let seq = seq?;
    let data = row.get("data")?.as_object()?;
    let usage = data
        .get("usage")
        .or_else(|| data.get("message").and_then(|msg| msg.get("usage")))
        .filter(|value| value.is_object())?;
    let input = usage_count(
        usage,
        &[
            "inputTokens",
            "input_tokens",
            "promptTokens",
            "prompt_tokens",
        ],
    );
    let output = usage_count(
        usage,
        &[
            "outputTokens",
            "output_tokens",
            "completionTokens",
            "completion_tokens",
        ],
    );
    if input.is_none() && output.is_none() {
        return None;
    }
    let input_tokens = input.unwrap_or(0);
    let output_tokens = output.unwrap_or(0);
    let cache_read_tokens = usage_count(
        usage,
        &[
            "cacheReadTokens",
            "cachedInputTokens",
            "cachedReadTokens",
            "cache_read_tokens",
            "prompt_cache_hit_tokens",
        ],
    );
    let cache_write_tokens = usage_count(
        usage,
        &[
            "cacheWriteTokens",
            "cacheCreationTokens",
            "cachedWriteTokens",
            "cache_write_tokens",
        ],
    );
    let reasoning_tokens = usage_count(
        usage,
        &["reasoningTokens", "thoughtTokens", "reasoning_tokens"],
    );
    let total_tokens = usage_count(usage, &["totalTokens", "total_tokens"]).unwrap_or_else(|| {
        input_tokens
            .saturating_add(cache_read_tokens.unwrap_or(0))
            .saturating_add(cache_write_tokens.unwrap_or(0))
            .saturating_add(output_tokens)
    });
    if total_tokens == 0 && input_tokens == 0 && output_tokens == 0 {
        return None;
    }
    let model = data
        .get("model")
        .or_else(|| usage.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Some(TurnUsage {
        seq,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        reasoning_tokens,
        total_tokens,
        model,
    })
}
