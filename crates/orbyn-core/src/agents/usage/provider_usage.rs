//! Provider-native usage normalization.
//!
//! One adapter turns each provider's own counters into canonical, disjoint usage tokens:
//! uncached input, output, cache read, cache write, reasoning (a subset of output when the
//! provider reports it inside), and an inclusive prompt total. It also assembles streaming
//! usage without double counting repeated terminal frames and keeps cumulative snapshots
//! distinguishable from increments.

use serde_json::Value;

pub use crate::agents::providers::adapter::{normalize_usage as normalize, provider_for_harness};

/// Which provider vocabulary a payload speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// OpenAI Chat Completions and Responses shapes, including compatible endpoints.
    OpenAi,
    /// Anthropic Messages (including Claude Code's result and streaming usage).
    Anthropic,
    /// DeepSeek direct API (hit/miss prompt cache counters).
    DeepSeek,
    /// Codex app-server `ThreadTokenUsage` (`total`, `last`, `modelContextWindow`).
    Codex,
    /// ACP agent usage and legacy camelCase usage records.
    Acp,
    Pi,
    Muse,
    Cursor,
    /// Any other compatible endpoint; camelCase and snake_case counters are accepted.
    Generic,
}

impl Provider {
    /// The vocabulary recorded when a run's usage event comes from `harness`.
    pub fn from_harness(harness: &str) -> Self {
        match harness {
            "claude" => Self::Anthropic,
            "codex" => Self::Codex,
            "deepseek" => Self::DeepSeek,
            "pi" => Self::Pi,
            "muse" => Self::Muse,
            "cursor" => Self::Cursor,
            "acp" | "antigravity" | "kiro" | "opencode" => Self::Acp,
            _ => Self::Generic,
        }
    }
}

/// Canonical usage tokens. `None` means the provider did not report that split; it is never
/// filled in with zero. When `total_only` is set the provider reported one undivided count:
/// it is preserved as a total, never moved into input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanonicalTokens {
    /// Uncached input tokens.
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    /// Inclusive prompt count (uncached input + cache reads + cache writes), when known.
    pub prompt: Option<u64>,
    /// Reasoning tokens. A subset of `output` when `reasoning_in_output` is true.
    pub reasoning: Option<u64>,
    pub reasoning_in_output: bool,
    /// One undivided total from a cumulative snapshot or bare total.
    pub total_only: Option<u64>,
}

impl CanonicalTokens {
    pub fn total(&self) -> Option<u64> {
        if let Some(total) = self.total_only {
            return Some(total);
        }
        let prompt_side = self.prompt.or_else(|| {
            self.input.map(|input| {
                input
                    .saturating_add(self.cache_read.unwrap_or(0))
                    .saturating_add(self.cache_write.unwrap_or(0))
            })
        })?;
        let mut total = prompt_side.saturating_add(self.output?);
        if let Some(reasoning) = self.reasoning
            && !self.reasoning_in_output
        {
            total = total.saturating_add(reasoning);
        }
        Some(total)
    }

    /// Effective input tokens for long-context thresholds and the cache-hit denominator.
    pub fn effective_input(&self) -> Option<u64> {
        self.prompt.or_else(|| {
            self.input.map(|input| {
                input
                    .saturating_add(self.cache_read.unwrap_or(0))
                    .saturating_add(self.cache_write.unwrap_or(0))
            })
        })
    }

    /// Cache hit rate: cache reads / (uncached input + cache reads + cache writes).
    /// `None` when either side is unknown; absent is not zero.
    pub fn cache_hit(&self) -> Option<f64> {
        let read = self.cache_read?;
        let input = self.effective_input()?;
        (input > 0).then_some(read as f64 / input as f64)
    }

    /// True when no billable counter is known.
    pub fn is_empty(&self) -> bool {
        self.total().is_none()
            && self.input.is_none()
            && self.output.is_none()
            && self.cache_read.is_none()
            && self.cache_write.is_none()
    }
}

/// One provider usage reading in canonical form.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedUsage {
    pub tokens: CanonicalTokens,
    /// `increment`, `cumulative` or `replacement`.
    pub semantics: &'static str,
    /// `billable` or `context`.
    pub operation: &'static str,
    pub tier: String,
    pub model: Option<String>,
    /// A cost the provider reported for the exact request (`usage.cost.total`), if any.
    pub reported_cost: Option<f64>,
    pub reported_currency: Option<String>,
    /// The provider's usage block alone (no prompt, headers or credentials), for unknown fields.
    pub raw_usage: Option<String>,
}

fn count(value: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_u64))
}

fn nested_count(value: &Value, outer: &str, inner: &str) -> Option<u64> {
    value
        .get(outer)
        .and_then(|details| details.get(inner))
        .and_then(Value::as_u64)
}

fn model_of(raw: &Value) -> Option<String> {
    ["model", "modelId", "model_id"]
        .into_iter()
        .find_map(|key| raw.get(key).and_then(Value::as_str))
        .or_else(|| raw.pointer("/model/id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Tier from a usage block's own speed/service-tier fields.
pub fn tier_of(raw: &Value) -> String {
    let speed = raw.get("speed").and_then(Value::as_str);
    if speed.map(str::trim) == Some("fast") {
        return "fast".to_owned();
    }
    let name = raw
        .get("service_tier")
        .or_else(|| raw.get("serviceTier"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    match name {
        None | Some("default" | "auto") => "standard".to_owned(),
        Some(tier @ ("standard" | "fast" | "priority" | "batch" | "flex")) => tier.to_owned(),
        Some(_) => "other".to_owned(),
    }
}

fn parsed(
    _provider: Provider,
    raw: &Value,
    tokens: CanonicalTokens,
    semantics: &'static str,
    operation: &'static str,
) -> ParsedUsage {
    let reported_cost = raw
        .pointer("/cost/total")
        .and_then(Value::as_f64)
        .or_else(|| raw.get("cost").and_then(Value::as_f64))
        .or_else(|| raw.get("reported_cost").and_then(Value::as_f64))
        .filter(|cost| cost.is_finite() && *cost >= 0.0);
    let reported_currency = raw
        .pointer("/cost/currency")
        .and_then(Value::as_str)
        .or_else(|| raw.get("currency").and_then(Value::as_str))
        .map(str::to_owned);
    ParsedUsage {
        tokens,
        semantics,
        operation,
        tier: tier_of(raw),
        model: model_of(raw),
        reported_cost,
        reported_currency,
        raw_usage: Some(raw.to_string()),
    }
}

fn openai_tokens(raw: &Value) -> Option<CanonicalTokens> {
    let prompt = count(raw, &["prompt_tokens", "input_tokens"])?;
    let output = count(raw, &["completion_tokens", "output_tokens"]);
    let cached = nested_count(raw, "prompt_tokens_details", "cached_tokens")
        .or_else(|| nested_count(raw, "input_tokens_details", "cached_tokens"))
        .or_else(|| count(raw, &["cached_tokens"]));
    let reasoning = nested_count(raw, "completion_tokens_details", "reasoning_tokens")
        .or_else(|| nested_count(raw, "output_tokens_details", "reasoning_tokens"))
        .or_else(|| count(raw, &["reasoning_tokens"]));
    // OpenAI bills no cache write; its cache is read-only from the client's view. Input
    // tokens include cached tokens, so the uncached part is only known when the cached
    // details were reported.
    Some(CanonicalTokens {
        input: cached.map(|cached| prompt.saturating_sub(cached)),
        output: output.or(Some(0)),
        cache_read: cached,
        // OpenAI has no cache-write counter; absent means not reported, not zero.
        cache_write: None,
        prompt: Some(prompt),
        reasoning,
        reasoning_in_output: true,
        total_only: None,
    })
}

fn deepseek_tokens(raw: &Value) -> Option<CanonicalTokens> {
    let prompt = count(raw, &["prompt_tokens"])?;
    let completion = count(raw, &["completion_tokens"]);
    let hit = count(raw, &["prompt_cache_hit_tokens"]);
    let miss = count(raw, &["prompt_cache_miss_tokens"]);
    let reasoning = nested_count(raw, "completion_tokens_details", "reasoning_tokens")
        .or_else(|| count(raw, &["reasoning_tokens"]));
    // Hit and miss split prompt_tokens; never add both back to it. An absent hit counter
    // leaves the cache split unknown rather than reporting 0%.
    let input = match (hit, miss) {
        (_, Some(miss)) => Some(miss),
        (Some(hit), None) => Some(prompt.saturating_sub(hit)),
        (None, None) => None,
    };
    Some(CanonicalTokens {
        input,
        output: completion.or(Some(0)),
        cache_read: hit,
        // DeepSeek reports hit/miss prompt tokens only; no cache-write counter exists.
        cache_write: None,
        prompt: Some(prompt),
        reasoning,
        reasoning_in_output: true,
        total_only: None,
    })
}

fn anthropic_tokens(raw: &Value) -> Option<CanonicalTokens> {
    let input = count(raw, &["input_tokens"]);
    let cache_read = count(raw, &["cache_read_input_tokens"]);
    let cache_write = count(raw, &["cache_creation_input_tokens"]);
    let output = count(raw, &["output_tokens"]);
    if input.is_none() && output.is_none() && cache_read.is_none() && cache_write.is_none() {
        return None;
    }
    // The cache_creation breakdown (5m/1h) splits the same cache_creation_input_tokens;
    // it never adds a second write charge.
    let _ = raw.get("cache_creation");
    // A message-start frame carries the full prompt; a message-delta frame carries only the
    // output delta (and sometimes cache counters). Absent cache counters mean zero only when
    // input_tokens is present; a lone output delta leaves them unknown for the merge to fill.
    let (cache_read, cache_write) = if input.is_some() {
        (
            Some(cache_read.unwrap_or(0)),
            Some(cache_write.unwrap_or(0)),
        )
    } else {
        (cache_read, cache_write)
    };
    let prompt = input.map(|input| {
        input
            .saturating_add(cache_read.unwrap_or(0))
            .saturating_add(cache_write.unwrap_or(0))
    });
    Some(CanonicalTokens {
        input,
        output,
        cache_read,
        cache_write,
        prompt,
        reasoning: None,
        reasoning_in_output: true,
        total_only: None,
    })
}

fn codex_token_usage(obj: &Value) -> Option<CanonicalTokens> {
    let input_raw = count(obj, &["inputTokens", "input_tokens"]);
    let cached = count(obj, &["cachedInputTokens", "cached_input_tokens"]);
    let output = count(obj, &["outputTokens", "output_tokens"]);
    let reasoning = count(
        obj,
        &[
            "reasoningOutputTokens",
            "reasoning_output_tokens",
            "reasoningTokens",
        ],
    );
    let cache_write = count(obj, &["cacheWriteTokens", "cache_write_tokens"]);
    if let Some(input_raw) = input_raw {
        let prompt = Some(input_raw);
        let input = cached.map(|cached| input_raw.saturating_sub(cached));
        return Some(CanonicalTokens {
            input,
            output: output.or(Some(0)),
            cache_read: cached,
            cache_write: cache_write.or(Some(0)),
            prompt,
            reasoning,
            reasoning_in_output: true,
            total_only: None,
        });
    }
    count(obj, &["totalTokens", "total_tokens", "tokens"]).map(|total| CanonicalTokens {
        total_only: Some(total),
        ..CanonicalTokens::default()
    })
}

fn codex_tokens(raw: &Value) -> Option<(CanonicalTokens, &'static str)> {
    if let Some(total) = raw.get("total").filter(|value| value.is_object()) {
        return codex_token_usage(total).map(|tokens| (tokens, "cumulative"));
    }
    if let Some(last) = raw.get("last").filter(|value| value.is_object()) {
        return codex_token_usage(last).map(|tokens| (tokens, "increment"));
    }
    None
}

fn generic_tokens(raw: &Value) -> Option<CanonicalTokens> {
    let input = count(raw, &["inputTokens", "input_tokens", "input"]);
    let output = count(raw, &["outputTokens", "output_tokens", "output"]);
    let cache_read = count(
        raw,
        &[
            "cacheReadTokens",
            "cacheRead",
            "cachedInputTokens",
            "cached_input_tokens",
            "cache_read_input_tokens",
        ],
    );
    let cache_write = count(
        raw,
        &[
            "cacheWriteTokens",
            "cacheWrite",
            "cache_creation_input_tokens",
        ],
    );
    let reasoning = count(
        raw,
        &[
            "reasoningTokens",
            "reasoning_tokens",
            "reasoningOutputTokens",
        ],
    );
    let explicit_input = input;
    if explicit_input.is_none() && output.is_none() {
        return count(raw, &["tokens", "totalTokens", "total_tokens"]).map(|total| {
            CanonicalTokens {
                total_only: Some(total),
                ..CanonicalTokens::default()
            }
        });
    }
    let prompt = explicit_input.map(|input| {
        input
            .saturating_add(cache_read.unwrap_or(0))
            .saturating_add(cache_write.unwrap_or(0))
    });
    Some(CanonicalTokens {
        input: explicit_input,
        output: output.or(Some(0)),
        cache_read,
        cache_write,
        prompt,
        reasoning,
        reasoning_in_output: true,
        total_only: None,
    })
}

/// True when the payload is a context-occupancy reading, not billable usage.
pub fn is_context_reading(raw: &Value) -> bool {
    let has_billable = count(
        raw,
        &[
            "inputTokens",
            "input_tokens",
            "outputTokens",
            "output_tokens",
            "tokens",
            "totalTokens",
            "total_tokens",
        ],
    )
    .is_some()
        || raw.get("total").is_some()
        || raw.get("last").is_some()
        || (raw.get("prompt_tokens").is_some() && raw.get("completion_tokens").is_some());
    !has_billable
        && (raw.get("used").is_some()
            || raw.get("size").is_some()
            || raw.get("contextWindow").is_some())
}

/// Normalizes one provider usage block. Returns `None` when the block carries no usage at all
/// (unknown, not zero). A context-occupancy block returns an `operation = "context"` reading
/// with no billable counters.
pub fn parse_usage(provider: Provider, raw: &Value) -> Option<ParsedUsage> {
    if is_context_reading(raw) {
        return Some(parsed(
            provider,
            raw,
            CanonicalTokens::default(),
            "cumulative",
            "context",
        ));
    }
    let (tokens, semantics) = match provider {
        Provider::OpenAi => (openai_tokens(raw)?, "increment"),
        Provider::Anthropic => (anthropic_tokens(raw)?, "increment"),
        Provider::DeepSeek => (deepseek_tokens(raw)?, "increment"),
        Provider::Codex => {
            codex_tokens(raw).or_else(|| openai_tokens(raw).map(|tokens| (tokens, "increment")))?
        }
        Provider::Acp | Provider::Pi | Provider::Muse | Provider::Cursor | Provider::Generic => {
            // A codex/camelCase `total` object or a bare camelCase usage block.
            if raw.get("total").is_some() || raw.get("last").is_some() {
                codex_tokens(raw)?
            } else if raw.get("prompt_tokens").is_some() {
                if provider == Provider::DeepSeek {
                    (deepseek_tokens(raw)?, "increment")
                } else {
                    (openai_tokens(raw)?, "increment")
                }
            } else {
                (generic_tokens(raw)?, "increment")
            }
        }
    };
    Some(parsed(provider, raw, tokens, semantics, "billable"))
}

fn merge_anthropic(base: CanonicalTokens, delta: CanonicalTokens) -> CanonicalTokens {
    let input = delta.input.or(base.input);
    let cache_read = delta.cache_read.or(base.cache_read);
    let cache_write = delta.cache_write.or(base.cache_write);
    let prompt = input.map(|input| {
        input
            .saturating_add(cache_read.unwrap_or(0))
            .saturating_add(cache_write.unwrap_or(0))
    });
    CanonicalTokens {
        input,
        output: delta.output.or(base.output),
        cache_read,
        cache_write,
        prompt: prompt.or(base.prompt),
        reasoning: delta.reasoning.or(base.reasoning),
        reasoning_in_output: true,
        total_only: base.total_only.or(delta.total_only),
    }
}

/// Stream usage assembly. Each frame is observed once; the latest cumulative usage wins, so
/// a repeated final frame or a repeated `message_delta` never increases totals. Usage from
/// an interrupted stream is preserved when the provider supplied it before the stream ended.
pub struct UsageStream {
    provider: Provider,
    start: Option<CanonicalTokens>,
    usage: Option<CanonicalTokens>,
    raw: Option<Value>,
    first_usage: Option<Value>,
}

impl UsageStream {
    pub fn new(provider: Provider) -> Self {
        Self {
            provider,
            start: None,
            usage: None,
            raw: None,
            first_usage: None,
        }
    }

    /// Observes one decoded frame. Returns true when it carried usage.
    pub fn observe(&mut self, frame: &Value) -> bool {
        let kind = frame.get("type").and_then(Value::as_str);
        match self.provider {
            Provider::Anthropic => self.observe_anthropic(kind, frame),
            _ => self.observe_openai(kind, frame),
        }
    }

    fn observe_anthropic(&mut self, kind: Option<&str>, frame: &Value) -> bool {
        let usage = match kind {
            Some("message_start") => frame.pointer("/message/usage"),
            Some("message_delta") | Some("message") => frame.get("usage"),
            Some("error") => frame.get("usage"),
            _ => None,
        };
        let Some(usage) = usage.filter(|value| value.is_object()) else {
            return false;
        };
        let Some(tokens) = anthropic_tokens(usage) else {
            return false;
        };
        if self.first_usage.is_none() {
            self.first_usage = Some(usage.clone());
        }
        match kind {
            Some("message_start") => {
                self.start = Some(tokens);
                if self.usage.is_none() {
                    self.usage = Some(tokens);
                }
            }
            _ => {
                let base = self.start.unwrap_or_default();
                self.usage = Some(merge_anthropic(base, tokens));
            }
        }
        // Keep the whole usage evidence: message_start carries the prompt and cache counters,
        // message_delta carries the final output count.
        let mut combined = match self.raw.take() {
            Some(Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        };
        let label = match kind {
            Some("message_start") => "message_start",
            Some("error") => "error",
            _ => "message_delta",
        };
        combined.insert(label.to_owned(), usage.clone());
        self.raw = Some(Value::Object(combined));
        true
    }

    fn observe_openai(&mut self, kind: Option<&str>, frame: &Value) -> bool {
        // Chat Completions chunks carry `usage` on the final chunk; Responses events carry
        // it on `response.completed` (and failed/incomplete responses may still supply it).
        let usage = frame
            .get("usage")
            .filter(|value| value.is_object())
            .or_else(|| {
                frame
                    .pointer("/response/usage")
                    .filter(|value| value.is_object())
            });
        let _ = kind;
        let Some(usage) = usage else {
            return false;
        };
        let tokens = match self.provider {
            Provider::DeepSeek => deepseek_tokens(usage),
            Provider::Codex => codex_tokens(usage)
                .map(|(tokens, _)| tokens)
                .or_else(|| openai_tokens(usage)),
            Provider::Acp
            | Provider::Pi
            | Provider::Muse
            | Provider::Cursor
            | Provider::Generic => generic_tokens(usage).or_else(|| openai_tokens(usage)),
            _ => openai_tokens(usage),
        };
        let Some(tokens) = tokens else {
            return false;
        };
        self.usage = Some(tokens);
        if self.first_usage.is_none() {
            self.first_usage = Some(usage.clone());
        }
        self.raw = Some(usage.clone());
        true
    }

    /// The stream's single usage event. `None` when the provider supplied no usage at all.
    pub fn finish(self) -> Option<ParsedUsage> {
        let tokens = self.usage?;
        let raw = self.raw.clone().unwrap_or(Value::Null);
        let evidence = self.first_usage.unwrap_or(raw);
        let provider = self.provider;
        let mut usage = parsed(provider, &evidence, tokens, "increment", "billable");
        usage.raw_usage = self.raw.map(|value| value.to_string());
        Some(usage)
    }
}
