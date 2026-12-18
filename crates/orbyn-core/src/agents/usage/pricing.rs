//! Rate-card selection and cost estimation.
//!
//! A request with a provider-reported cost is priced by that report. Every other request is
//! priced from the configured rate card (or the built-in Antigravity rates), choosing the
//! latest effective rate on or before the request day. Rates are never guessed: a missing
//! price, an unknown token split or a tier with no rate leaves the request unpriced rather
//! than charging the standard rate. Currencies are kept separate.

use orbyn_contracts::{ModelPrice, ServerSettings, TokenCosts};

use super::provider_usage::CanonicalTokens;
use super::{Tokens, antigravity::antigravity_rate_model, opencode_usage::is_free_model};

pub(super) const DEFAULT_CURRENCY: &str = "USD";

/// Built-in fallback standard-tier pricing (USD per 1M tokens) for Gemini 4 and 3.8 Flash.
pub(super) fn built_in_antigravity_price(model: &str) -> Option<ModelPrice> {
    let (input, output, cache_read) = match model {
        "gemini-4-neon" => (2.0, 12.0, 0.2),
        "gemini-4-carbon" => (2.0, 10.0, 0.2),
        "gemini-4-hydrogen" => (1.5, 7.5, 0.15),
        "gemini-4-argon" => (2.0, 10.0, 0.1),
        "gemini-3.8-flash" => (0.75, 3.75, 0.075),
        _ => return None,
    };
    Some(ModelPrice {
        model: model.to_owned(),
        input,
        output,
        cache_read,
        cache_write: 0.0,
        ..ModelPrice::default()
    })
}

fn zero_price() -> ModelPrice {
    ModelPrice {
        model: String::new(),
        ..ModelPrice::default()
    }
}

fn currency_of(price: &ModelPrice) -> String {
    price
        .currency
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_ascii_uppercase)
        .unwrap_or_else(|| DEFAULT_CURRENCY.to_owned())
}

/// The effective rate chosen for one request or one history bucket.
#[derive(Clone, Debug)]
pub(super) struct AppliedRate {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub source: &'static str,
    pub currency: String,
    pub version: String,
    /// The long-context rates, resolved per token type against the standard rates.
    pub long_context: Option<LongContextRates>,
    /// Long-context rule exists; aggregate history cannot apply it per request.
    pub long_context_threshold: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LongContextRates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

impl AppliedRate {
    fn from_price(price: &ModelPrice, source: &'static str, version: String) -> Self {
        let long_context = price.long_context_threshold.map(|_| LongContextRates {
            input: price.long_context_input.unwrap_or(price.input),
            output: price.long_context_output.unwrap_or(price.output),
            cache_read: price.long_context_cache_read.unwrap_or(price.cache_read),
            cache_write: price.long_context_cache_write.unwrap_or(price.cache_write),
        });
        Self {
            input: price.input,
            output: price.output,
            cache_read: price.cache_read,
            cache_write: price.cache_write,
            source,
            currency: currency_of(price),
            version,
            long_context,
            long_context_threshold: price.long_context_threshold,
        }
    }
}

fn tier_matches(price: &ModelPrice, tier: &str) -> bool {
    price.tier.as_deref().unwrap_or("standard") == tier
}

fn effective_on(price: &ModelPrice, day: &str) -> bool {
    price
        .effective_from
        .as_deref()
        .is_none_or(|from| from <= day)
}

/// The latest effective rate for `name` and `tier` on `day` (or the latest overall when
/// `day` is empty). An undated rate applies to every day and loses to a dated rate.
fn latest_rate<'a>(
    settings: &'a ServerSettings,
    name: &str,
    tier: &str,
    day: &str,
) -> Option<&'a ModelPrice> {
    settings
        .model_prices
        .iter()
        .filter(|price| price.model == name && tier_matches(price, tier))
        .filter(|price| day.is_empty() || effective_on(price, day))
        .max_by(|left, right| {
            left.effective_from
                .as_deref()
                .unwrap_or("")
                .cmp(right.effective_from.as_deref().unwrap_or(""))
        })
}

/// Extracts the model name from a JSON 2-tuple model ID emitted by DeepSeek ACP
/// (e.g. `["deepseek-official","deepseek-v4-flash"]` -> `deepseek-v4-flash`).
pub(crate) fn normalize_deepseek_tuple_model(model: &str) -> Option<String> {
    let trimmed = model.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return None;
    }
    let items: Vec<String> = serde_json::from_str(trimmed).ok()?;
    if items.len() != 2 {
        return None;
    }
    let name = items[1].trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Chooses the rate for `model` and `tier` on `day`: an exact user rate, the normalized
/// DeepSeek tuple or Antigravity model, a provider-prefixed model's rate model, then the
/// built-in Antigravity rates. Another tier never borrows the standard rate.
pub(super) fn select_rate(
    settings: &ServerSettings,
    engine: &str,
    model: &str,
    tier: &str,
    day: &str,
) -> Option<AppliedRate> {
    let deepseek_model = normalize_deepseek_tuple_model(model);
    let base_model = deepseek_model.as_deref().unwrap_or(model);
    if engine == "opencode" && is_free_model(base_model) {
        let price = zero_price();
        return Some(AppliedRate::from_price(&price, "free", "free".to_owned()));
    }
    let normalized = antigravity_rate_model(base_model);
    let mut candidates: Vec<&str> = vec![model];
    if let Some(ref ds) = deepseek_model {
        candidates.push(ds.as_str());
    }
    if normalized != base_model {
        candidates.push(&normalized);
    }
    if let Some((_, rate_model)) = base_model.split_once('/') {
        candidates.push(rate_model);
    }
    for name in candidates {
        if let Some(price) = latest_rate(settings, name, tier, day) {
            let version = price
                .effective_from
                .clone()
                .unwrap_or_else(|| "undated".to_owned());
            return Some(AppliedRate::from_price(price, "rate_card", version));
        }
    }
    if tier == "standard"
        && let Some(price) = built_in_antigravity_price(&normalized)
    {
        return Some(AppliedRate::from_price(
            &price,
            "built_in",
            "built-in".to_owned(),
        ));
    }
    None
}

fn rate_at(rate: &AppliedRate, long_context: bool) -> (f64, f64, f64, f64) {
    match (long_context, rate.long_context) {
        (true, Some(wide)) => (wide.input, wide.output, wide.cache_read, wide.cache_write),
        _ => (rate.input, rate.output, rate.cache_read, rate.cache_write),
    }
}

fn cost_of(
    (input_rate, output_rate, cache_read_rate, cache_write_rate): (f64, f64, f64, f64),
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    separate_reasoning: u64,
) -> TokenCosts {
    let rate = |count: u64, per_million: f64| count as f64 / 1_000_000.0 * per_million;
    TokenCosts {
        input: rate(input, input_rate),
        output: rate(output.saturating_add(separate_reasoning), output_rate),
        cache_read: rate(cache_read, cache_read_rate),
        cache_write: rate(cache_write, cache_write_rate),
    }
}

pub(super) fn split_total(costs: &TokenCosts) -> f64 {
    costs.input + costs.output + costs.cache_read + costs.cache_write
}

/// Rate-card cost for one canonical request, applying the long-context rule when the
/// request's effective input exceeds its threshold. `None` when the split is unknown.
pub(super) fn estimate_tokens(rate: &AppliedRate, tokens: &CanonicalTokens) -> Option<TokenCosts> {
    if tokens.total_only.is_some() {
        return None;
    }
    let input = tokens.input?;
    let output = tokens.output?;
    let cache_read = tokens.cache_read.unwrap_or(0);
    let cache_write = tokens.cache_write.unwrap_or(0);
    let effective_input = input.saturating_add(cache_read).saturating_add(cache_write);
    let long_context = rate
        .long_context_threshold
        .is_some_and(|threshold| effective_input > threshold)
        && rate.long_context.is_some();
    let separate_reasoning = match (tokens.reasoning, tokens.reasoning_in_output) {
        (Some(reasoning), false) => reasoning,
        _ => 0,
    };
    Some(cost_of(
        rate_at(rate, long_context),
        input,
        output,
        cache_read,
        cache_write,
        separate_reasoning,
    ))
}

/// Rate-card cost for an aggregate history bucket. Long-context rules need one request's
/// input, so a bucket is priced at the standard rates and the caller records the caveat.
pub(super) fn estimate_aggregate(rate: &AppliedRate, tokens: Tokens) -> Option<TokenCosts> {
    if tokens.total() == 0 {
        return None;
    }
    Some(cost_of(
        rate_at(rate, false),
        tokens.input,
        tokens.output,
        tokens.cache_read,
        tokens.cache_write,
        0,
    ))
}

/// Where one request's cost came from.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RequestPrice {
    pub estimated_cost: Option<f64>,
    pub cost_currency: Option<String>,
    pub pricing_source: &'static str,
    pub rate_version: Option<String>,
    pub cost_split: Option<TokenCosts>,
}

/// Prices one request: a provider-reported charge replaces the estimate for that request;
/// otherwise the rate card applies. `None` for reported cost means no report, not zero.
#[allow(clippy::too_many_arguments)]
pub(super) fn price_request(
    settings: &ServerSettings,
    engine: &str,
    model: Option<&str>,
    tier: &str,
    day: &str,
    tokens: &CanonicalTokens,
    reported_cost: Option<f64>,
    reported_currency: Option<&str>,
) -> RequestPrice {
    if reported_cost.is_some_and(|cost| cost.is_finite() && cost >= 0.0) {
        let currency = reported_currency
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_ascii_uppercase);
        return RequestPrice {
            estimated_cost: None,
            cost_currency: Some(currency.unwrap_or_else(|| DEFAULT_CURRENCY.to_owned())),
            pricing_source: "reported",
            rate_version: None,
            cost_split: None,
        };
    }
    let Some(model) = model else {
        return RequestPrice {
            estimated_cost: None,
            cost_currency: None,
            pricing_source: "unpriced",
            rate_version: None,
            cost_split: None,
        };
    };
    let Some(rate) = select_rate(settings, engine, model, tier, day) else {
        return RequestPrice {
            estimated_cost: None,
            cost_currency: None,
            pricing_source: "unpriced",
            rate_version: None,
            cost_split: None,
        };
    };
    match estimate_tokens(&rate, tokens) {
        Some(costs) => RequestPrice {
            estimated_cost: Some(split_total(&costs)),
            cost_currency: Some(rate.currency.clone()),
            pricing_source: rate.source,
            rate_version: Some(rate.version.clone()),
            cost_split: Some(costs),
        },
        None => RequestPrice {
            estimated_cost: None,
            cost_currency: None,
            pricing_source: "unpriced",
            rate_version: Some(rate.version.clone()),
            cost_split: None,
        },
    }
}

/// Compatibility helper for callers that only need the rate model of an alias-resolved model.
pub(super) fn price_for(
    settings: &ServerSettings,
    engine: &str,
    model: &str,
    tier: &str,
    day: &str,
) -> Option<AppliedRate> {
    select_rate(settings, engine, model, tier, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_deepseek_acp_tuple_model_ids() {
        assert_eq!(
            normalize_deepseek_tuple_model(r#"["deepseek-official","deepseek-v4-flash"]"#),
            Some("deepseek-v4-flash".to_owned())
        );
        assert_eq!(normalize_deepseek_tuple_model("deepseek-v4-flash"), None);
        assert_eq!(normalize_deepseek_tuple_model(r#"["only-one"]"#), None);
        assert_eq!(normalize_deepseek_tuple_model(r#"["a","b","c"]"#), None);
        assert_eq!(normalize_deepseek_tuple_model(r#"["a",""]"#), None);
    }

    #[test]
    fn select_rate_matches_deepseek_tuple_against_configured_rate_and_leaves_unconfigured_unpriced()
    {
        let mut settings = crate::store::default_settings();
        assert!(
            select_rate(
                &settings,
                "deepseek",
                r#"["deepseek-official","deepseek-v4-flash"]"#,
                "standard",
                "2026-12-18",
            )
            .is_none(),
            "unconfigured DeepSeek model must stay honestly unpriced"
        );
        settings.model_prices.push(ModelPrice {
            model: "deepseek-v4-flash".to_owned(),
            input: 0.27,
            output: 1.10,
            cache_read: 0.07,
            cache_write: 0.0,
            ..ModelPrice::default()
        });
        let rate = select_rate(
            &settings,
            "deepseek",
            r#"["deepseek-official","deepseek-v4-flash"]"#,
            "standard",
            "2026-12-18",
        )
        .expect("configured DeepSeek rate should match tuple model id");
        assert_eq!(rate.source, "rate_card");
        assert!((rate.input - 0.27).abs() < 1e-9);
        assert!((rate.cache_read - 0.07).abs() < 1e-9);
    }
}
