use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    AccountUsage, CurrencyUsage, DailyUsage, DeviceUsageSummary, EngineUsage, ModelUsage,
    ServerSettings, TierUsage, TokenCosts, UsageContribution,
};

use super::pricing::{self, DEFAULT_CURRENCY};
pub(super) use super::pricing::{price_for, split_total};
#[cfg(test)]
use super::scan::ScanResult;
use super::{FIRST_CLASS_PROVIDERS, Tokens};

/// One day's tokens and the priced parts of their cost.
#[derive(Clone, Default)]
pub(super) struct DayAcc {
    tokens: u64,
    costs: CostBook,
}

impl DayAcc {
    fn add(
        &mut self,
        tokens: u64,
        estimated: Option<f64>,
        estimated_currency: Option<&str>,
        reported: Option<f64>,
        reported_currency: Option<&str>,
    ) {
        self.tokens = self.tokens.saturating_add(tokens);
        self.costs.add_estimated(estimated, estimated_currency);
        self.costs.add_reported(reported, reported_currency);
    }

    fn into_usage(self, date: String) -> DailyUsage {
        let (estimated_cost, cost_currency) = self.costs.one_estimated();
        let (reported_cost, reported_currency) = self.costs.one_reported();
        DailyUsage {
            date,
            tokens: self.tokens,
            estimated_cost,
            reported_cost,
            cost_currency,
            reported_currency,
        }
    }
}

/// Cost totals separated by currency so different currencies are never added together.
#[derive(Clone, Default)]
struct CostBook {
    estimated: BTreeMap<String, f64>,
    reported: BTreeMap<String, f64>,
    tokens: BTreeMap<String, u64>,
}

fn normalize_currency(currency: Option<&str>) -> String {
    currency
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_ascii_uppercase)
        .unwrap_or_else(|| DEFAULT_CURRENCY.to_owned())
}

impl CostBook {
    fn add_estimated(&mut self, cost: Option<f64>, currency: Option<&str>) {
        if let Some(cost) = cost.filter(|cost| cost.is_finite() && *cost >= 0.0) {
            *self
                .estimated
                .entry(normalize_currency(currency))
                .or_default() += cost;
        }
    }

    fn add_reported(&mut self, cost: Option<f64>, currency: Option<&str>) {
        if let Some(cost) = cost.filter(|cost| cost.is_finite() && *cost >= 0.0) {
            *self
                .reported
                .entry(normalize_currency(currency))
                .or_default() += cost;
        }
    }

    fn add_tokens(&mut self, tokens: u64, currency: Option<&str>) {
        if tokens > 0 {
            *self.tokens.entry(normalize_currency(currency)).or_default() += tokens;
        }
    }

    fn one_estimated(&self) -> (Option<f64>, Option<String>) {
        if self.estimated.len() == 1 {
            let (currency, cost) = self.estimated.iter().next().expect("one entry");
            (Some(*cost), Some(currency.clone()))
        } else {
            (None, None)
        }
    }

    fn one_reported(&self) -> (Option<f64>, Option<String>) {
        if self.reported.len() == 1 {
            let (currency, cost) = self.reported.iter().next().expect("one entry");
            (Some(*cost), Some(currency.clone()))
        } else {
            (None, None)
        }
    }

    fn merge(&mut self, other: &CostBook) {
        for (currency, cost) in &other.estimated {
            *self.estimated.entry(currency.clone()).or_default() += cost;
        }
        for (currency, cost) in &other.reported {
            *self.reported.entry(currency.clone()).or_default() += cost;
        }
        for (currency, tokens) in &other.tokens {
            *self.tokens.entry(currency.clone()).or_default() += tokens;
        }
    }

    fn by_currency(&self) -> Vec<CurrencyUsage> {
        let mut currencies: BTreeSet<&String> = BTreeSet::new();
        currencies.extend(self.estimated.keys());
        currencies.extend(self.reported.keys());
        currencies.extend(self.tokens.keys());
        currencies
            .into_iter()
            .map(|currency| CurrencyUsage {
                currency: currency.clone(),
                tokens: self.tokens.get(currency).copied().unwrap_or(0),
                estimated_cost: self.estimated.get(currency).copied(),
                reported_cost: self.reported.get(currency).copied(),
            })
            .collect()
    }
}

#[derive(Clone, Default)]
struct TierAccum {
    tokens: Tokens,
    unknown: u64,
    reasoning: u64,
    costs: CostBook,
    split: BTreeMap<String, TokenCosts>,
    unpriced: u64,
    sources: BTreeSet<String>,
    versions: BTreeSet<String>,
}

impl TierAccum {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        tokens: Tokens,
        unknown: u64,
        reasoning: u64,
        estimated: Option<f64>,
        estimated_currency: Option<&str>,
        split: Option<TokenCosts>,
        source: Option<&str>,
        version: Option<&str>,
        reported: Option<f64>,
        reported_currency: Option<&str>,
        unpriced: u64,
    ) {
        self.tokens.add(tokens);
        self.unknown = self.unknown.saturating_add(unknown);
        self.reasoning = self.reasoning.saturating_add(reasoning);
        self.costs.add_estimated(estimated, estimated_currency);
        self.costs.add_reported(reported, reported_currency);
        if let (Some(split), Some(currency)) = (split, estimated_currency) {
            let slot = self
                .split
                .entry(normalize_currency(Some(currency)))
                .or_default();
            slot.input += split.input;
            slot.output += split.output;
            slot.cache_read += split.cache_read;
            slot.cache_write += split.cache_write;
        }
        if let Some(source) = source {
            self.sources.insert(source.to_owned());
        }
        if reported.is_some() {
            self.sources.insert("reported".to_owned());
        }
        if let Some(version) = version {
            self.versions.insert(version.to_owned());
        }
        if let Some(currency) = reported_currency {
            self.costs
                .tokens
                .entry(normalize_currency(Some(currency)))
                .or_default();
        }
        // Record which currency priced these tokens: reported cost wins when present.
        let priced_currency = if reported.is_some() {
            reported_currency
        } else if estimated.is_some() {
            estimated_currency
        } else {
            None
        };
        if let Some(currency) = priced_currency {
            self.costs
                .add_tokens(tokens.total().saturating_add(unknown), Some(currency));
        }
        self.unpriced = self.unpriced.saturating_add(unpriced);
    }
}

#[derive(Default)]
struct ModelAcc {
    tiers: BTreeMap<String, TierAccum>,
    days: BTreeMap<String, DayAcc>,
}

#[derive(Default)]
struct AccountAcc {
    tokens: Tokens,
    unknown: u64,
    reasoning: u64,
    costs: CostBook,
    unpriced: u64,
    models: BTreeSet<String>,
    sources: BTreeSet<String>,
    versions: BTreeSet<String>,
}

fn pricing_source(sources: &BTreeSet<String>) -> String {
    let rate_sources: BTreeSet<&str> = sources
        .iter()
        .filter(|source| *source != "reported")
        .map(String::as_str)
        .collect();
    match (sources.contains("reported"), rate_sources.len()) {
        (false, 0) => "unpriced".to_owned(),
        (true, 0) => "reported".to_owned(),
        (false, 1) => rate_sources
            .iter()
            .next()
            .copied()
            .unwrap_or("unpriced")
            .to_owned(),
        _ => "mixed".to_owned(),
    }
}

fn single_version(versions: &BTreeSet<String>) -> Option<String> {
    if versions.len() == 1 {
        versions.iter().next().cloned()
    } else {
        None
    }
}

fn model_usage_accum(
    engine: &str,
    model: String,
    accum: ModelAcc,
    settings: &ServerSettings,
    coverage: &mut Vec<String>,
) -> ModelUsage {
    let _ = (engine, settings);
    let mut tokens = Tokens::default();
    let mut costs = CostBook::default();
    let mut split: BTreeMap<String, TokenCosts> = BTreeMap::new();
    let mut unpriced = 0u64;
    let mut unknown = 0u64;
    let mut reasoning = 0u64;
    let mut sources: BTreeSet<String> = BTreeSet::new();
    let mut versions: BTreeSet<String> = BTreeSet::new();
    let tiers = accum
        .tiers
        .into_iter()
        .map(|(tier, tier_acc)| {
            tokens.add(tier_acc.tokens);
            unknown = unknown.saturating_add(tier_acc.unknown);
            reasoning = reasoning.saturating_add(tier_acc.reasoning);
            costs.merge(&tier_acc.costs);
            for (currency, tier_split) in &tier_acc.split {
                let slot = split.entry(currency.clone()).or_default();
                slot.input += tier_split.input;
                slot.output += tier_split.output;
                slot.cache_read += tier_split.cache_read;
                slot.cache_write += tier_split.cache_write;
            }
            unpriced = unpriced.saturating_add(tier_acc.unpriced);
            sources.extend(tier_acc.sources.iter().cloned());
            versions.extend(tier_acc.versions.iter().cloned());
            let (estimated_cost, _) = tier_acc.costs.one_estimated();
            let (reported_cost, _) = tier_acc.costs.one_reported();
            TierUsage {
                tier,
                tokens: tier_acc.tokens.total().saturating_add(tier_acc.unknown),
                estimated_cost,
                reported_cost,
            }
        })
        .collect();
    let (estimated_cost, cost_currency) = costs.one_estimated();
    let (reported_cost, reported_currency) = costs.one_reported();
    let split_currencies = split.len();
    let cost_split = if split_currencies == 1 {
        split.into_values().next()
    } else {
        None
    };
    if split_currencies > 1 {
        coverage.push(format!(
            "{model}: different currencies are kept separate; the per-token-type split is not combined."
        ));
    }
    let day_usage = accum
        .days
        .into_iter()
        .map(|(date, day)| day.into_usage(date))
        .collect();
    ModelUsage {
        model,
        input_tokens: tokens.input,
        output_tokens: tokens.output,
        cache_read_tokens: tokens.cache_read,
        cache_write_tokens: tokens.cache_write,
        estimated_cost,
        reported_cost,
        reported_currency,
        cost_currency,
        pricing_source: Some(pricing_source(&sources)),
        rate_version: single_version(&versions),
        costs_by_currency: costs.by_currency(),
        reasoning_tokens: reasoning,
        reasoning_in_output: true,
        unknown_tokens: unknown,
        cost_split,
        tiers,
        unpriced_tokens: unpriced,
        days: day_usage,
    }
}

#[cfg(test)]
pub(super) fn model_usage(
    engine: &str,
    model: String,
    tiers: BTreeMap<String, Tokens>,
    days: BTreeMap<String, DayAcc>,
    settings: &ServerSettings,
) -> ModelUsage {
    let mut coverage = Vec::new();
    let mut accum = ModelAcc {
        tiers: BTreeMap::new(),
        days,
    };
    for (tier, tokens) in tiers {
        let mut tier_acc = TierAccum::default();
        let estimated = price_for(settings, engine, &model, &tier, "").and_then(|rate| {
            pricing::estimate_aggregate(&rate, tokens)
                .map(|split| (split_total(&split), rate, split))
        });
        let (cost, source, version, split, currency) = match estimated {
            Some((cost, rate, split)) => (
                Some(cost),
                Some(rate.source),
                Some(rate.version),
                Some(split),
                Some(rate.currency),
            ),
            None => (None, None, None, None, None),
        };
        let unpriced = if cost.is_some() { 0 } else { tokens.total() };
        tier_acc.add(
            tokens,
            0,
            0,
            cost,
            currency.as_deref(),
            split,
            source,
            version.as_deref(),
            None,
            None,
            unpriced,
        );
        accum.tiers.insert(tier, tier_acc);
    }
    let _ = engine;
    model_usage_accum(engine, model, accum, settings, &mut coverage)
}

/// `YYYY-MM-DD` of the first day inside a period of `days`, today included.
pub(super) fn period_start(days: u32) -> String {
    let today = time::OffsetDateTime::now_utc().date();
    (today - time::Duration::days(i64::from(days.max(1)) - 1)).to_string()
}

/// One row of a history or request, before it is priced and summed.
#[derive(Clone, Default)]
pub(super) struct Entry {
    pub(super) day: String,
    pub(super) model: String,
    pub(super) tier: String,
    pub(super) tokens: Tokens,
    /// Tokens reported without a token-type split, counted in totals but never as input.
    pub(super) unknown: u64,
    /// Reasoning tokens; a subset of `tokens.output` when the provider includes them there.
    pub(super) reasoning: u64,
    /// Provider-reported cost for the tokens in this entry, when reported.
    pub(super) reported_cost: Option<f64>,
    pub(super) reported_currency: Option<String>,
    /// True when the cost was already decided per request (ledger rows).
    pub(super) priced: bool,
    pub(super) estimated_cost: Option<f64>,
    pub(super) estimated_currency: Option<String>,
    pub(super) estimated_split: Option<TokenCosts>,
    pub(super) rate_source: Option<String>,
    pub(super) rate_version: Option<String>,
    /// Account/connection alias; absent means the engine family's own account.
    pub(super) account: Option<String>,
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

/// Price and sum one engine's entries. Provider-reported cost is kept separate from the
/// rate-card estimate; currencies are never combined; unknown splits stay unpriced.
#[cfg(test)]
pub(super) fn summarize_entries(
    engine: &str,
    source: Source,
    entries: impl Iterator<Item = Entry>,
    settings: &ServerSettings,
    since: Option<&str>,
) -> EngineUsage {
    summarize_entries_with(engine, source, entries, settings, since, Vec::new())
}

pub(super) fn summarize_entries_with(
    engine: &str,
    source: Source,
    entries: impl Iterator<Item = Entry>,
    settings: &ServerSettings,
    since: Option<&str>,
    mut coverage: Vec<String>,
) -> EngineUsage {
    let Source {
        status,
        scanned,
        skipped,
        history_path,
    } = source;
    let mut models: BTreeMap<String, ModelAcc> = BTreeMap::new();
    let mut engine_days: BTreeMap<String, DayAcc> = BTreeMap::new();
    let mut accounts: BTreeMap<String, AccountAcc> = BTreeMap::new();
    let mut long_context_caveat = false;
    for Entry {
        day,
        model,
        tier,
        tokens,
        unknown,
        reasoning,
        reported_cost,
        reported_currency,
        priced,
        estimated_cost,
        estimated_currency,
        estimated_split,
        rate_source,
        rate_version,
        account,
    } in entries
    {
        if since.is_some_and(|since| day.as_str() < since) {
            continue;
        }
        let model = resolve_model(settings, &model);
        let total_tokens = tokens.total().saturating_add(unknown);
        let account = account
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| engine.to_owned());
        let reported = reported_cost.filter(|cost| cost.is_finite() && *cost >= 0.0);
        let (estimated, est_currency, split, source, version) = if priced {
            (
                estimated_cost.filter(|cost| cost.is_finite() && *cost >= 0.0),
                estimated_currency,
                estimated_split,
                rate_source,
                rate_version,
            )
        } else if reported.is_some() {
            // A provider-reported charge replaces the rate-card estimate for these tokens.
            (None, None, None, None, None)
        } else if let Some(rate) = price_for(settings, engine, &model, &tier, &day) {
            let costs = pricing::estimate_aggregate(&rate, tokens);
            let cost = costs.as_ref().map(split_total);
            long_context_caveat |= rate.long_context_threshold.is_some();
            (
                cost,
                costs.as_ref().map(|_| rate.currency.clone()),
                costs,
                Some(rate.source.to_owned()),
                Some(rate.version.clone()),
            )
        } else {
            (None, None, None, None, None)
        };
        // Unpriced tokens: reported cost covers the request's tokens; an estimate covers
        // known splits; unknown splits and unrated tokens stay unpriced.
        let unpriced = if reported.is_some() {
            0
        } else if estimated.is_some() {
            unknown
        } else {
            total_tokens
        };
        let priced_currency = if reported.is_some() {
            reported_currency.as_deref()
        } else if estimated.is_some() {
            est_currency.as_deref()
        } else {
            None
        };
        // Per-model, per-account and per-day figures.
        let model_acc = models.entry(model.clone()).or_default();
        let tier_acc = model_acc.tiers.entry(tier.clone()).or_default();
        tier_acc.add(
            tokens,
            unknown,
            reasoning,
            estimated,
            est_currency.as_deref(),
            split,
            source.as_deref(),
            version.as_deref(),
            reported,
            reported_currency.as_deref(),
            unpriced,
        );
        let day_acc = |days: &mut BTreeMap<String, DayAcc>| {
            days.entry(day.clone()).or_default().add(
                total_tokens,
                estimated,
                est_currency.as_deref(),
                reported,
                reported_currency.as_deref(),
            );
        };
        day_acc(&mut model_acc.days);
        day_acc(&mut engine_days);
        let account_acc = accounts.entry(account).or_default();
        account_acc.tokens.add(tokens);
        account_acc.unknown = account_acc.unknown.saturating_add(unknown);
        account_acc.reasoning = account_acc.reasoning.saturating_add(reasoning);
        account_acc
            .costs
            .add_estimated(estimated, est_currency.as_deref());
        account_acc
            .costs
            .add_reported(reported, reported_currency.as_deref());
        if let Some(currency) = priced_currency {
            account_acc.costs.add_tokens(total_tokens, Some(currency));
        }
        account_acc.unpriced = account_acc.unpriced.saturating_add(unpriced);
        account_acc.models.insert(model.clone());
        if reported.is_some() {
            account_acc.sources.insert("reported".to_owned());
        }
        if let Some(source) = &source {
            account_acc.sources.insert(source.clone());
        }
        if let Some(version) = &version {
            account_acc.versions.insert(version.clone());
        }
    }
    let mut model_usages: Vec<ModelUsage> = Vec::with_capacity(models.len());
    for (model, accum) in models {
        model_usages.push(model_usage_accum(
            engine,
            model,
            accum,
            settings,
            &mut coverage,
        ));
    }
    let mut unpriced_tokens = 0u64;
    let mut unknown_tokens = 0u64;
    let mut reasoning_tokens = 0u64;
    let mut input_tokens = 0u64;
    let mut output_tokens = 0u64;
    let mut cache_read_tokens = 0u64;
    let mut cache_write_tokens = 0u64;
    for model in &model_usages {
        input_tokens = input_tokens.saturating_add(model.input_tokens);
        output_tokens = output_tokens.saturating_add(model.output_tokens);
        cache_read_tokens = cache_read_tokens.saturating_add(model.cache_read_tokens);
        cache_write_tokens = cache_write_tokens.saturating_add(model.cache_write_tokens);
        unpriced_tokens = unpriced_tokens.saturating_add(model.unpriced_tokens);
        unknown_tokens = unknown_tokens.saturating_add(model.unknown_tokens);
        reasoning_tokens = reasoning_tokens.saturating_add(model.reasoning_tokens);
    }
    // `costs_by_currency` from models is exact; recompute the books from it so absent
    // currencies (None) are not misread as zero.
    let mut engine_costs = CostBook::default();
    for model in &model_usages {
        for currency in &model.costs_by_currency {
            if let Some(cost) = currency.estimated_cost {
                *engine_costs
                    .estimated
                    .entry(currency.currency.clone())
                    .or_default() += cost;
            }
            if let Some(cost) = currency.reported_cost {
                *engine_costs
                    .reported
                    .entry(currency.currency.clone())
                    .or_default() += cost;
            }
            *engine_costs
                .tokens
                .entry(currency.currency.clone())
                .or_default() += currency.tokens;
        }
    }
    let (estimated_cost, cost_currency) = engine_costs.one_estimated();
    let (reported_cost, reported_currency) = engine_costs.one_reported();
    let days = engine_days
        .into_iter()
        .map(|(date, day)| day.into_usage(date))
        .collect();
    let accounts = accounts
        .into_iter()
        .map(|(account, acc)| {
            let (estimated_cost, cost_currency) = acc.costs.one_estimated();
            let (reported_cost, reported_currency) = acc.costs.one_reported();
            AccountUsage {
                account,
                tokens: acc.tokens.total().saturating_add(acc.unknown),
                input_tokens: acc.tokens.input,
                output_tokens: acc.tokens.output,
                cache_read_tokens: acc.tokens.cache_read,
                cache_write_tokens: acc.tokens.cache_write,
                reasoning_tokens: acc.reasoning,
                unknown_tokens: acc.unknown,
                unpriced_tokens: acc.unpriced,
                estimated_cost,
                reported_cost,
                cost_currency,
                reported_currency,
                costs_by_currency: acc.costs.by_currency(),
                models: acc.models.into_iter().collect(),
                coverage: Vec::new(),
            }
        })
        .collect();
    if long_context_caveat {
        coverage.push(
            "A configured rate has long-context pricing; aggregated history is estimated at standard rates because one request's input is unknown."
                .to_owned(),
        );
    }
    if unknown_tokens > 0 {
        coverage.push(format!("{unknown_tokens} tokens reported without a token-type split are counted in totals but not as input and cannot be priced from a rate card."));
    }
    EngineUsage {
        engine: engine.to_owned(),
        status,
        files_scanned: scanned,
        files_skipped: skipped,
        history_path,
        models: model_usages,
        days,
        estimated_cost,
        reported_cost,
        cost_currency,
        reported_currency,
        costs_by_currency: engine_costs.by_currency(),
        unpriced_tokens,
        unknown_tokens,
        reasoning_tokens,
        accounts,
        contributions: Vec::new(),
        coverage,
        billed_cents: None,
        billed_read: None,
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
            ..Entry::default()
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
    pub(super) coverage: Vec<String>,
    pub(super) contributions: Vec<UsageContribution>,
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
        let usage = summarize_entries_with(
            &item.engine,
            item.source.clone(),
            item.entries.iter().cloned(),
            settings,
            since,
            item.coverage.clone(),
        );
        if usage.status == "scanned" {
            scanned_engines.push(usage.engine.clone());
        }
        for day in &usage.days {
            total_tokens = total_tokens.saturating_add(day.tokens);
            for cost in [day.estimated_cost, day.reported_cost]
                .into_iter()
                .flatten()
            {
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
