//! Normalized model usage accounting, cost estimation, and finite run-budget stop limits.
//! Pure Rust with zero network, OS, or storage dependencies.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::protocol::UsageDelta;

const TOKENS_PER_MILLION: f64 = 1_000_000.0;

/// How a provider reports `cached_read_tokens` relative to `input_tokens`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CacheInputAccounting {
    /// `input_tokens` already includes `cached_read_tokens` (e.g., OpenAI).
    #[default]
    InclusiveOfInput,
    /// `input_tokens` excludes `cached_read_tokens` (e.g., Anthropic).
    ExclusiveOfInput,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PriceCard {
    pub input_usd_per_million: Option<f64>,
    pub output_usd_per_million: Option<f64>,
    pub cached_read_usd_per_million: Option<f64>,
    pub cache_write_usd_per_million: Option<f64>,
    pub reasoning_usd_per_million: Option<f64>,
    #[serde(default)]
    pub cache_input_accounting: CacheInputAccounting,
    pub price_source: Option<String>,
    pub currency: Option<String>,
    pub price_effective_date: Option<String>,
}

/// Cumulative normalized usage; unknown counters stay `None` and reasoning is never double-counted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NormalizedUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    #[serde(default)]
    pub has_unknown_required_usage: bool,
    pub price_source: Option<String>,
    pub currency: Option<String>,
    pub price_effective_date: Option<String>,
    pub estimated_cost_usd: Option<f64>,
}

fn add_opt(slot: &mut Option<u64>, delta: Option<u64>) {
    if let Some(v) = delta {
        *slot = Some(slot.unwrap_or(0).saturating_add(v));
    }
}

fn valid_rate(rate: Option<f64>) -> Option<f64> {
    rate.filter(|r| r.is_finite() && *r >= 0.0)
}

impl NormalizedUsage {
    /// Merges a turn delta using default OpenAI-style (`InclusiveOfInput`) cache accounting.
    pub fn merge_turn_usage(&mut self, delta: &UsageDelta) {
        self.merge_turn_usage_with_accounting(delta, CacheInputAccounting::InclusiveOfInput);
    }

    /// Merges a turn delta with explicit cache-input accounting.
    /// If any merged turn omits required billed counters (`input_tokens` or `output_tokens`),
    /// `has_unknown_required_usage` is set and `estimated_cost_usd` is cleared so cost fails closed.
    pub fn merge_turn_usage_with_accounting(
        &mut self,
        delta: &UsageDelta,
        accounting: CacheInputAccounting,
    ) {
        if delta.input_tokens.is_none() || delta.output_tokens.is_none() {
            self.has_unknown_required_usage = true;
            self.estimated_cost_usd = None;
        }
        add_opt(&mut self.input_tokens, delta.input_tokens);
        add_opt(&mut self.output_tokens, delta.output_tokens);
        add_opt(&mut self.cached_read_tokens, delta.cached_read_tokens);
        add_opt(&mut self.cache_write_tokens, delta.cache_write_tokens);
        add_opt(&mut self.reasoning_tokens, delta.reasoning_tokens);

        if let Some(total) = delta.total_tokens {
            add_opt(&mut self.total_tokens, Some(total));
        } else if let (Some(i), Some(o)) = (delta.input_tokens, delta.output_tokens) {
            let extra_cache = match accounting {
                CacheInputAccounting::InclusiveOfInput => delta.cache_write_tokens.unwrap_or(0),
                CacheInputAccounting::ExclusiveOfInput => delta
                    .cached_read_tokens
                    .unwrap_or(0)
                    .saturating_add(delta.cache_write_tokens.unwrap_or(0)),
            };
            add_opt(
                &mut self.total_tokens,
                Some(i.saturating_add(o).saturating_add(extra_cache)),
            );
        }
    }

    /// Computes cost using `pricing.cache_input_accounting`.
    /// Returns `None` if any turn omitted required usage or any required rate is unknown/invalid.
    pub fn compute_cost(&self, pricing: &PriceCard) -> Option<f64> {
        self.compute_cost_with_accounting(pricing, pricing.cache_input_accounting)
    }

    /// Computes cost with explicit [`CacheInputAccounting`] semantics.
    pub fn compute_cost_with_accounting(
        &self,
        pricing: &PriceCard,
        accounting: CacheInputAccounting,
    ) -> Option<f64> {
        if self.has_unknown_required_usage {
            return None;
        }
        let input = self.input_tokens?;
        let output = self.output_tokens?;
        let in_rate = valid_rate(pricing.input_usd_per_million)?;
        let out_rate = valid_rate(pricing.output_usd_per_million)?;

        let cached_read = match self.cached_read_tokens {
            Some(t) if t > 0 => Some((t, valid_rate(pricing.cached_read_usd_per_million)?)),
            _ => None,
        };
        let cache_write = match self.cache_write_tokens {
            Some(t) if t > 0 => Some((t, valid_rate(pricing.cache_write_usd_per_million)?)),
            _ => None,
        };

        let uncached_in = match accounting {
            CacheInputAccounting::InclusiveOfInput => cached_read
                .map(|(c, _)| input.saturating_sub(c))
                .unwrap_or(input),
            CacheInputAccounting::ExclusiveOfInput => input,
        };
        let mut cost = (uncached_in as f64 / TOKENS_PER_MILLION) * in_rate;
        if let Some((t, r)) = cached_read {
            cost += (t as f64 / TOKENS_PER_MILLION) * r;
        }
        if let Some((t, r)) = cache_write {
            cost += (t as f64 / TOKENS_PER_MILLION) * r;
        }

        // Never double-count reasoning tokens when billing output.
        match (self.reasoning_tokens, pricing.reasoning_usd_per_million) {
            (Some(r_tok), Some(_)) if r_tok > 0 => {
                let r_rate = valid_rate(pricing.reasoning_usd_per_million)?;
                let billed_r = r_tok.min(output);
                cost += (output.saturating_sub(billed_r) as f64 / TOKENS_PER_MILLION) * out_rate;
                cost += (billed_r as f64 / TOKENS_PER_MILLION) * r_rate;
            }
            _ => cost += (output as f64 / TOKENS_PER_MILLION) * out_rate,
        }

        (cost.is_finite() && cost >= 0.0).then_some(cost)
    }

    pub fn apply_pricing(&mut self, pricing: &PriceCard) -> Option<f64> {
        let computed = self.compute_cost(pricing);
        self.estimated_cost_usd = computed;
        self.price_source = pricing.price_source.clone();
        self.currency = pricing.currency.clone();
        self.price_effective_date = pricing.price_effective_date.clone();
        computed
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunBudgetLimits {
    pub max_wall_time_ms: u64,
    pub max_turns: u32,
    pub max_tool_calls: u32,
    pub max_repeated_identical_actions: u32,
    pub max_spend_usd: Option<f64>,
}

impl Default for RunBudgetLimits {
    fn default() -> Self {
        Self {
            max_wall_time_ms: 300_000,
            max_turns: 32,
            max_tool_calls: 64,
            max_repeated_identical_actions: 3,
            max_spend_usd: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BudgetStopReason {
    WallTimeExceeded,
    TurnLimitExceeded,
    ToolCallLimitExceeded,
    RepeatedActionLoop { action_key: String, count: u32 },
    SpendLimitExceeded,
    UnknownPriceCannotSatisfyCap,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunBudgetTracker {
    limits: RunBudgetLimits,
    elapsed_wall_time_ms: u64,
    turns: u32,
    tool_calls: u32,
    action_counts: BTreeMap<String, u32>,
    usage: NormalizedUsage,
}

impl RunBudgetTracker {
    pub fn new(limits: RunBudgetLimits) -> Self {
        Self {
            limits,
            elapsed_wall_time_ms: 0,
            turns: 0,
            tool_calls: 0,
            action_counts: BTreeMap::new(),
            usage: NormalizedUsage::default(),
        }
    }

    pub fn usage(&self) -> &NormalizedUsage {
        &self.usage
    }

    pub fn elapsed_wall_time_ms(&self) -> u64 {
        self.elapsed_wall_time_ms
    }

    /// Monotonically updates observed wall-clock duration and enforces `max_wall_time_ms`.
    pub fn record_wall_time_ms(&mut self, elapsed_ms: u64) -> Option<BudgetStopReason> {
        self.elapsed_wall_time_ms = self.elapsed_wall_time_ms.max(elapsed_ms);
        (self.elapsed_wall_time_ms > self.limits.max_wall_time_ms)
            .then_some(BudgetStopReason::WallTimeExceeded)
    }

    pub fn record_turn(&mut self) -> Option<BudgetStopReason> {
        self.turns = self.turns.saturating_add(1);
        (self.turns > self.limits.max_turns).then_some(BudgetStopReason::TurnLimitExceeded)
    }

    pub fn record_tool_call(
        &mut self,
        tool_name: &str,
        request_digest: &str,
    ) -> Option<BudgetStopReason> {
        self.tool_calls = self.tool_calls.saturating_add(1);
        if self.tool_calls > self.limits.max_tool_calls {
            return Some(BudgetStopReason::ToolCallLimitExceeded);
        }
        let action_key = format!("{tool_name}:{request_digest}");
        let count = self.action_counts.entry(action_key.clone()).or_insert(0);
        *count = count.saturating_add(1);
        (*count > self.limits.max_repeated_identical_actions).then_some(
            BudgetStopReason::RepeatedActionLoop {
                action_key,
                count: *count,
            },
        )
    }

    pub fn record_usage(
        &mut self,
        delta: &UsageDelta,
        pricing: Option<&PriceCard>,
    ) -> Option<BudgetStopReason> {
        let accounting = pricing
            .map(|p| p.cache_input_accounting)
            .unwrap_or_default();
        self.usage
            .merge_turn_usage_with_accounting(delta, accounting);
        if let Some(card) = pricing {
            self.usage.apply_pricing(card);
        } else {
            self.usage.estimated_cost_usd = None;
        }
        self.check_spend_cap()
    }

    pub fn check_spend_cap(&self) -> Option<BudgetStopReason> {
        let cap = self.limits.max_spend_usd?;
        if !cap.is_finite() || cap < 0.0 || self.usage.has_unknown_required_usage {
            return Some(BudgetStopReason::UnknownPriceCannotSatisfyCap);
        }
        match self.usage.estimated_cost_usd {
            Some(cost) if cost.is_finite() && cost >= 0.0 => {
                (cost > cap).then_some(BudgetStopReason::SpendLimitExceeded)
            }
            _ => Some(BudgetStopReason::UnknownPriceCannotSatisfyCap),
        }
    }
}
