use std::borrow::Cow;
use std::collections::BTreeMap;

use orbyn_contracts::{
    DailyUsage, DeviceUsageSummary, EngineUsage, ModelPrice, ModelUsage, ServerSettings, TierUsage,
    TokenCosts,
};

use super::antigravity::antigravity_rate_model;
#[cfg(test)]
use super::scan::ScanResult;
use super::{FIRST_CLASS_PROVIDERS, STANDARD_TIER, Tokens};

pub(super) fn cost_split(tokens: Tokens, price: &ModelPrice) -> TokenCosts {
    let rate = |count: u64, per_million: f64| count as f64 / 1_000_000.0 * per_million;
    TokenCosts {
        input: rate(tokens.input, price.input),
        output: rate(tokens.output, price.output),
        cache_read: rate(tokens.cache_read, price.cache_read),
        cache_write: rate(tokens.cache_write, price.cache_write),
    }
}

pub(super) fn split_total(costs: &TokenCosts) -> f64 {
    costs.input + costs.output + costs.cache_read + costs.cache_write
}

/// Built-in fallback standard-tier pricing (USD per 1M tokens) for Gemini 4 and 3.8 Flash.
fn built_in_antigravity_price(model: &str) -> Option<ModelPrice> {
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
        tier: None,
    })
}

/// A tier's own rate, or the model's standard rate for the standard tier. Another
/// tier never borrows the standard rate, since engines bill those differently.
/// Provider-prefixed ids (`<provider>/<rateModel>`, such as Pi's) fall back to
/// `<rateModel>` when no exact provider-prefixed rate is configured.
pub(super) fn price_for<'a>(
    settings: &'a ServerSettings,
    model: &str,
    tier: &str,
) -> Option<Cow<'a, ModelPrice>> {
    let find_user = |name: &str| {
        settings.model_prices.iter().find(|price| {
            price.model == name && price.tier.as_deref().unwrap_or(STANDARD_TIER) == tier
        })
    };
    if let Some(price) = find_user(model) {
        return Some(Cow::Borrowed(price));
    }
    let normalized = antigravity_rate_model(model);
    if normalized != model
        && let Some(price) = find_user(&normalized)
    {
        return Some(Cow::Borrowed(price));
    }
    if let Some((_, rate_model)) = model.split_once('/')
        && let Some(price) = find_user(rate_model)
    {
        return Some(Cow::Borrowed(price));
    }
    if tier == STANDARD_TIER {
        return built_in_antigravity_price(&normalized).map(Cow::Owned);
    }
    None
}

/// One day's tokens and the priced part of their cost.
#[derive(Clone, Copy, Default)]
pub(super) struct Day {
    tokens: u64,
    cost: Option<f64>,
}

impl Day {
    fn add(&mut self, tokens: Tokens, cost: Option<f64>) {
        self.tokens += tokens.total();
        if let Some(cost) = cost {
            self.cost = Some(self.cost.unwrap_or(0.0) + cost);
        }
    }
}

fn daily(days: BTreeMap<String, Day>) -> Vec<DailyUsage> {
    days.into_iter()
        .map(|(date, day)| DailyUsage {
            date,
            tokens: day.tokens,
            estimated_cost: day.cost,
        })
        .collect()
}

fn zero_price() -> &'static ModelPrice {
    static FREE: std::sync::OnceLock<ModelPrice> = std::sync::OnceLock::new();
    FREE.get_or_init(|| ModelPrice {
        model: String::new(),
        input: 0.0,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tier: None,
    })
}

fn price_for_engine<'a>(
    engine: &str,
    settings: &'a ServerSettings,
    model: &str,
    tier: &str,
) -> Option<Cow<'a, ModelPrice>> {
    if engine == "opencode" && super::opencode_usage::is_free_model(model) {
        return Some(Cow::Borrowed(zero_price()));
    }
    price_for(settings, model, tier)
}

#[derive(Clone, Copy, Default)]
struct TierAccum {
    tokens: Tokens,
    table_tokens: Tokens,
    reported_cost: Option<f64>,
}

impl TierAccum {
    fn add(&mut self, tokens: Tokens, reported_cost: Option<f64>) {
        self.tokens.add(tokens);
        if let Some(cost) = reported_cost {
            self.reported_cost = Some(self.reported_cost.unwrap_or(0.0) + cost);
        } else {
            self.table_tokens.add(tokens);
        }
    }
}

#[cfg(test)]
pub(super) fn model_usage(
    engine: &str,
    model: String,
    tiers: BTreeMap<String, Tokens>,
    days: BTreeMap<String, Day>,
    settings: &ServerSettings,
) -> ModelUsage {
    let accum = tiers
        .into_iter()
        .map(|(tier, tokens)| {
            (
                tier,
                TierAccum {
                    tokens,
                    table_tokens: tokens,
                    reported_cost: None,
                },
            )
        })
        .collect();
    model_usage_accum(engine, model, accum, days, settings)
}

fn model_usage_accum(
    engine: &str,
    model: String,
    tiers: BTreeMap<String, TierAccum>,
    days: BTreeMap<String, Day>,
    settings: &ServerSettings,
) -> ModelUsage {
    let mut tokens = Tokens::default();
    let mut split: Option<TokenCosts> = None;
    let mut reported_total: Option<f64> = None;
    let mut unpriced = 0;
    let tiers = tiers
        .into_iter()
        .map(|(tier, accum)| {
            tokens.add(accum.tokens);
            let table_costs = if accum.table_tokens.total() > 0 {
                price_for_engine(engine, settings, &model, &tier)
                    .map(|price| cost_split(accum.table_tokens, price.as_ref()))
            } else {
                None
            };
            if let Some(costs) = &table_costs {
                let sum = split.get_or_insert(TokenCosts {
                    input: 0.0,
                    output: 0.0,
                    cache_read: 0.0,
                    cache_write: 0.0,
                });
                sum.input += costs.input;
                sum.output += costs.output;
                sum.cache_read += costs.cache_read;
                sum.cache_write += costs.cache_write;
            } else if accum.table_tokens.total() > 0 {
                unpriced += accum.table_tokens.total();
            }
            if let Some(cost) = accum.reported_cost {
                reported_total = Some(reported_total.unwrap_or(0.0) + cost);
            }
            let tier_cost = match (accum.reported_cost, table_costs.as_ref().map(split_total)) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            TierUsage {
                tier,
                tokens: accum.tokens.total(),
                estimated_cost: tier_cost,
            }
        })
        .collect();
    let estimated_cost = match (reported_total, split.as_ref().map(split_total)) {
        (Some(a), Some(b)) => Some(a + b),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    ModelUsage {
        estimated_cost,
        cost_split: split,
        tiers,
        unpriced_tokens: unpriced,
        days: daily(days),
        model,
        input_tokens: tokens.input,
        output_tokens: tokens.output,
        cache_read_tokens: tokens.cache_read,
        cache_write_tokens: tokens.cache_write,
    }
}

/// `YYYY-MM-DD` of the first day inside a period of `days`, today included.
pub(super) fn period_start(days: u32) -> String {
    let today = time::OffsetDateTime::now_utc().date();
    (today - time::Duration::days(i64::from(days.max(1)) - 1)).to_string()
}

/// One row of a history, before it is priced and summed.
#[derive(Clone)]
pub(super) struct Entry {
    pub(super) day: String,
    pub(super) model: String,
    pub(super) tier: String,
    pub(super) tokens: Tokens,
    pub(super) reported_cost: Option<f64>,
}

/// What reading one engine's history found, apart from its tokens.
#[derive(Clone)]
pub(super) struct Source {
    pub(super) status: String,
    pub(super) scanned: u32,
    pub(super) skipped: u32,
    pub(super) history_path: Option<String>,
}

pub(super) fn resolve_model(settings: &ServerSettings, model: &str) -> String {
    settings
        .model_aliases
        .iter()
        .find(|alias| alias.model == model)
        .map_or_else(|| model.to_owned(), |alias| alias.counts_as.clone())
}

pub(super) fn summarize_entries(
    engine: &str,
    source: Source,
    entries: impl Iterator<Item = Entry>,
    settings: &ServerSettings,
    since: Option<&str>,
) -> EngineUsage {
    let Source {
        status,
        scanned,
        skipped,
        history_path,
    } = source;
    let mut models: BTreeMap<String, BTreeMap<String, TierAccum>> = BTreeMap::new();
    let mut model_days: BTreeMap<String, BTreeMap<String, Day>> = BTreeMap::new();
    let mut days: BTreeMap<String, Day> = BTreeMap::new();
    for Entry {
        day,
        model,
        tier,
        tokens,
        reported_cost,
    } in entries
    {
        if since.is_some_and(|since| day.as_str() < since) {
            continue;
        }
        let model = resolve_model(settings, &model);
        let cost = reported_cost.or_else(|| {
            price_for_engine(engine, settings, &model, &tier)
                .map(|price| split_total(&cost_split(tokens, price.as_ref())))
        });
        model_days
            .entry(model.clone())
            .or_default()
            .entry(day.clone())
            .or_default()
            .add(tokens, cost);
        models
            .entry(model)
            .or_default()
            .entry(tier)
            .or_default()
            .add(tokens, reported_cost);
        days.entry(day).or_default().add(tokens, cost);
    }
    EngineUsage {
        engine: engine.to_owned(),
        status,
        files_scanned: scanned,
        files_skipped: skipped,
        history_path,
        models: models
            .into_iter()
            .map(|(model, tiers)| {
                let days = model_days.remove(&model).unwrap_or_default();
                model_usage_accum(engine, model, tiers, days, settings)
            })
            .collect(),
        days: daily(days),
        billed_cents: None,
    }
}

#[cfg(test)]
pub(super) fn summarize(
    engine: &str,
    (status, scanned, skipped, totals, history_path): ScanResult,
    settings: &ServerSettings,
    since: Option<&str>,
) -> EngineUsage {
    let entries = totals
        .into_iter()
        .map(|((day, model, tier), tokens)| Entry {
            day,
            model,
            tier,
            tokens,
            reported_cost: None,
        });
    let source = Source {
        status,
        scanned,
        skipped,
        history_path,
    };
    summarize_entries(engine, source, entries, settings, since)
}

#[derive(Clone)]
pub(super) struct LocalEngineData {
    pub(super) engine: String,
    pub(super) source: Source,
    pub(super) entries: Vec<Entry>,
}

pub(super) fn engine_sort_key(engine: &str) -> (usize, &str) {
    let rank = FIRST_CLASS_PROVIDERS
        .iter()
        .position(|&known| known == engine)
        .unwrap_or(FIRST_CLASS_PROVIDERS.len());
    (rank, engine)
}

pub(super) fn is_valid_snapshot_day(day: &str) -> bool {
    let bytes = day.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    let Ok(month) = day[5..7].parse::<u8>() else {
        return false;
    };
    let Ok(day_num) = day[8..10].parse::<u8>() else {
        return false;
    };
    (1..=12).contains(&month) && (1..=31).contains(&day_num)
}

pub(super) struct DeviceMeta {
    pub(super) device_id: String,
    pub(super) device_name: String,
    pub(super) os: String,
    pub(super) is_self: bool,
    pub(super) scanned_at: String,
}

pub(super) fn summarize_device_summary(
    meta: DeviceMeta,
    engines_data: &[LocalEngineData],
    settings: &ServerSettings,
    since: Option<&str>,
) -> DeviceUsageSummary {
    let mut total_tokens = 0u64;
    let mut total_cost: Option<f64> = None;
    let mut scanned_engines: Vec<String> = Vec::new();
    for item in engines_data {
        let usage = summarize_entries(
            &item.engine,
            item.source.clone(),
            item.entries.iter().cloned(),
            settings,
            since,
        );
        if usage.status == "scanned" {
            scanned_engines.push(usage.engine.clone());
        }
        for day in &usage.days {
            total_tokens = total_tokens.saturating_add(day.tokens);
            if let Some(cost) = day.estimated_cost {
                total_cost = Some(total_cost.unwrap_or(0.0) + cost);
            }
        }
    }
    scanned_engines.sort_by(|a, b| engine_sort_key(a).cmp(&engine_sort_key(b)));
    scanned_engines.dedup();
    DeviceUsageSummary {
        device_id: meta.device_id,
        device_name: meta.device_name,
        os: meta.os,
        is_self: meta.is_self,
        scanned_at: meta.scanned_at,
        total_tokens,
        total_cost,
        engines: scanned_engines,
    }
}
