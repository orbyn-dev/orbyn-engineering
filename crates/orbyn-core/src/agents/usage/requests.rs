//! Request-level usage identity and mapping between provider usage, the store and the API.

use orbyn_contracts::{ServerSettings, UsageRequestPage, UsageRequestRow};
use serde_json::Value;

use super::pricing::{self, DEFAULT_CURRENCY};
use super::provider_usage::{CanonicalTokens, ParsedUsage, Provider, parse_usage};
use super::summarize::{Entry, period_start, resolve_model};
use super::{Tokens, UsageCenter};
use crate::error::{CoreError, Result};
use crate::store::{NewUsageRequest, StoredUsageRequest};

/// Everything that identifies one observed usage event. Missing attribution stays `None`;
/// nothing is filled in from the thread's current state.
#[derive(Clone, Debug, Default)]
pub struct RequestIdentity {
    /// An explicit dedupe key; when absent it is derived from the fields below.
    pub request_key: Option<String>,
    pub workspace: Option<String>,
    /// Connection or account alias: a provider instance id, or the engine's own id.
    pub account: String,
    /// Engine family, such as `claude` or `codex`.
    pub harness: String,
    /// Actual backend serving the request, when known.
    pub backend: Option<String>,
    pub endpoint: Option<String>,
    pub runtime_version: Option<String>,
    pub session: Option<String>,
    pub run: Option<String>,
    pub bot: Option<String>,
    pub attempt: u32,
    pub request_id: Option<String>,
    pub sequence: u32,
    /// RFC 3339 UTC timestamp of the request or the snapshot that reported it.
    pub at: String,
    /// UTC day (`YYYY-MM-DD`) of `at`.
    pub day: String,
    /// `provider_response`, `stream_final`, `history_scan`, `run_usage` or `device_import`.
    pub evidence: String,
    /// `user`, `background`, `title`, `compaction`, `overhead` or `unknown`.
    pub activity: String,
    /// The model resolved for the run at request time, when the payload itself does not name it.
    pub model: Option<String>,
    pub tier: Option<String>,
    /// Overrides the provider's `semantics` when a caller knows better (for example an
    /// imported cumulative snapshot).
    pub semantics: Option<String>,
    /// Overrides the provider's `operation` (`billable` or `context`).
    pub operation: Option<String>,
    /// Overrides a payload that only carries a provider-reported cost.
    pub reported_cost: Option<f64>,
    pub reported_currency: Option<String>,
    pub parent_key: Option<String>,
    /// `none`, `included_in_parent`, `includes_children`, `included_in_history`,
    /// `included_in_account` or `unreconciled`.
    pub overlap: Option<String>,
}

fn non_empty(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|value| !value.is_empty())
}

/// UTC day (`YYYY-MM-DD`) of an RFC 3339 timestamp, so a timestamp with a local offset lands
/// on the UTC day rather than its local day (a request at 00:30 +11:00 belongs to the prior
/// UTC day).
pub fn utc_day(timestamp: &str) -> Option<String> {
    time::OffsetDateTime::parse(timestamp, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(|at| at.to_offset(time::UtcOffset::UTC).date().to_string())
}

/// Derives the request's stable key: an explicit key, else the provider request id scoped by
/// session/account/harness/attempt, else timestamp plus sequence. A retry with a higher
/// `attempt` is a new key and therefore a new billable request.
pub fn request_key(identity: &RequestIdentity) -> String {
    if let Some(key) = non_empty(identity.request_key.as_deref()) {
        return key.to_owned();
    }
    let scope = non_empty(identity.session.as_deref())
        .or_else(|| non_empty(identity.run.as_deref()))
        .unwrap_or("-");
    match non_empty(identity.request_id.as_deref()) {
        Some(id) => format!(
            "{}:{}:{}:{}:a{}",
            identity.harness, identity.account, scope, id, identity.attempt
        ),
        None => format!(
            "{}:{}:{}:{}:s{}-a{}",
            identity.harness,
            identity.account,
            scope,
            identity.at,
            identity.sequence,
            identity.attempt
        ),
    }
}

/// Canonical tokens from a parsed payload or a stored row.
pub(super) fn canonical_tokens(row: &StoredUsageRequest) -> CanonicalTokens {
    let total_only =
        if row.input_tokens.is_none() && row.output_tokens.is_none() && row.prompt_tokens.is_none()
        {
            row.total_tokens
        } else {
            None
        };
    CanonicalTokens {
        input: row.input_tokens,
        output: row.output_tokens,
        cache_read: row.cache_read_tokens,
        cache_write: row.cache_write_tokens,
        prompt: row.prompt_tokens,
        reasoning: row.reasoning_tokens,
        reasoning_in_output: row.reasoning_in_output,
        total_only,
    }
}

/// Aggregate tokens for a stored row, its unknown-split count and its reasoning count. A known
/// prompt with an unknown cache split is kept as unknown input-side tokens; separate reasoning
/// is folded into output for totals and reported separately.
pub(super) fn row_tokens(row: &StoredUsageRequest) -> (Tokens, u64, u64) {
    if row.operation != "billable" {
        return (Tokens::default(), 0, 0);
    }
    let tokens = canonical_tokens(row);
    let unknown = if tokens.total_only.is_some() {
        tokens.total_only.unwrap_or(0)
    } else if tokens.input.is_none() && tokens.prompt.is_some() {
        tokens.prompt.unwrap_or(0)
    } else {
        0
    };
    let mut output = tokens.output.unwrap_or(0);
    if let Some(reasoning) = tokens.reasoning
        && !tokens.reasoning_in_output
    {
        output = output.saturating_add(reasoning);
    }
    (
        Tokens {
            input: if unknown > 0 {
                0
            } else {
                tokens.input.unwrap_or(0)
            },
            output,
            cache_read: if unknown > 0 {
                0
            } else {
                tokens.cache_read.unwrap_or(0)
            },
            cache_write: if unknown > 0 {
                0
            } else {
                tokens.cache_write.unwrap_or(0)
            },
        },
        unknown,
        tokens.reasoning.unwrap_or(0),
    )
}

fn currency_or_default(currency: Option<&str>) -> String {
    currency
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_ascii_uppercase)
        .unwrap_or_else(|| DEFAULT_CURRENCY.to_owned())
}

/// The pricing decision for one stored request: reported cost replaces the estimate for that
/// request; otherwise the effective rate card applies.
pub(super) fn price_row(
    settings: &ServerSettings,
    row: &StoredUsageRequest,
) -> (pricing::RequestPrice, Option<String>) {
    let tokens = canonical_tokens(row);
    let resolved_model = non_empty(row.model.as_deref()).map(|model| {
        let canonical = pricing::normalize_deepseek_tuple_model(model);
        resolve_model(settings, canonical.as_deref().unwrap_or(model))
    });
    let price = pricing::price_request(
        settings,
        &row.harness,
        resolved_model.as_deref(),
        &row.tier,
        &row.day,
        &tokens,
        row.reported_cost,
        row.reported_currency.as_deref(),
    );
    (price, resolved_model)
}

/// Builds the store row for one parsed usage reading.
pub fn ledger_request_from_parsed(
    identity: &RequestIdentity,
    _provider: Provider,
    parsed: &ParsedUsage,
) -> NewUsageRequest {
    let tokens = parsed.tokens;
    let day = if identity.day.trim().is_empty() {
        utc_day(&identity.at).unwrap_or_default()
    } else {
        identity.day.clone()
    };
    let model = parsed
        .model
        .clone()
        .or_else(|| non_empty(identity.model.as_deref()).map(str::to_owned));
    let tier = non_empty(identity.tier.as_deref())
        .map(str::to_owned)
        .unwrap_or_else(|| parsed.tier.clone());
    let evidence = non_empty(Some(identity.evidence.as_str()))
        .unwrap_or("provider_response")
        .to_owned();
    let activity = non_empty(Some(identity.activity.as_str()))
        .unwrap_or("user")
        .to_owned();
    let operation = identity
        .operation
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(parsed.operation)
        .to_owned();
    let semantics = identity
        .semantics
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(parsed.semantics)
        .to_owned();
    let overlap = non_empty(identity.overlap.as_deref())
        .unwrap_or("none")
        .to_owned();
    NewUsageRequest {
        request_key: request_key(identity),
        workspace: identity.workspace.clone(),
        account: identity.account.clone(),
        harness: identity.harness.clone(),
        backend: identity.backend.clone(),
        endpoint: identity.endpoint.clone(),
        runtime_version: identity.runtime_version.clone(),
        session: identity.session.clone(),
        run: identity.run.clone(),
        bot: identity.bot.clone(),
        attempt: identity.attempt,
        request_id: identity.request_id.clone(),
        sequence: identity.sequence,
        at: identity.at.clone(),
        day,
        evidence,
        activity,
        model,
        tier,
        input_tokens: tokens.input,
        output_tokens: tokens.output,
        cache_read_tokens: tokens.cache_read,
        cache_write_tokens: tokens.cache_write,
        prompt_tokens: tokens.prompt,
        reasoning_tokens: tokens.reasoning,
        reasoning_in_output: tokens.reasoning_in_output,
        total_tokens: tokens.total(),
        semantics,
        operation,
        replaces_key: None,
        reported_cost: identity.reported_cost.or(parsed.reported_cost),
        reported_currency: identity
            .reported_currency
            .clone()
            .or_else(|| parsed.reported_currency.clone()),
        parent_key: identity.parent_key.clone(),
        overlap,
        raw_usage: parsed.raw_usage.clone(),
    }
}

/// Builds the store row for one provider usage block, using `Provider` vocabulary.
pub fn ledger_request(
    identity: &RequestIdentity,
    provider: Provider,
    raw_usage: &Value,
) -> Option<NewUsageRequest> {
    let parsed = parse_usage(provider, raw_usage)?;
    Some(ledger_request_from_parsed(identity, provider, &parsed))
}

/// Turns one stored request into the API's request row, pricing it and marking whether it
/// contributes to measured totals.
pub fn request_row(settings: &ServerSettings, row: &StoredUsageRequest) -> UsageRequestRow {
    let (price, resolved_model) = price_row(settings, row);
    let reported_cost = row
        .reported_cost
        .filter(|cost| cost.is_finite() && *cost >= 0.0);
    let billable = row.operation == "billable"
        && !matches!(
            row.overlap.as_str(),
            "included_in_parent" | "included_in_history" | "included_in_account"
        );
    UsageRequestRow {
        id: row.id,
        request_key: row.request_key.clone(),
        workspace: row.workspace.clone(),
        account: row.account.clone(),
        harness: row.harness.clone(),
        backend: row.backend.clone(),
        endpoint: row.endpoint.clone(),
        runtime_version: row.runtime_version.clone(),
        session: row.session.clone(),
        run: row.run.clone(),
        bot: row.bot.clone(),
        attempt: row.attempt,
        request_id: row.request_id.clone(),
        sequence: row.sequence,
        at: row.at.clone(),
        day: row.day.clone(),
        evidence: row.evidence.clone(),
        activity: row.activity.clone(),
        model: resolved_model,
        tier: row.tier.clone(),
        input_tokens: row.input_tokens,
        output_tokens: row.output_tokens,
        cache_read_tokens: row.cache_read_tokens,
        cache_write_tokens: row.cache_write_tokens,
        prompt_tokens: row.prompt_tokens,
        reasoning_tokens: row.reasoning_tokens,
        reasoning_in_output: row.reasoning_in_output,
        total_tokens: row.total_tokens,
        semantics: row.semantics.clone(),
        operation: row.operation.clone(),
        reported_cost,
        reported_currency: reported_cost
            .map(|_| currency_or_default(row.reported_currency.as_deref())),
        estimated_cost: price.estimated_cost,
        cost_currency: if price.estimated_cost.is_some() {
            price.cost_currency.clone()
        } else {
            None
        },
        pricing_source: price.pricing_source.to_owned(),
        rate_version: price.rate_version,
        parent_key: row.parent_key.clone(),
        overlap: row.overlap.clone(),
        billable,
    }
}

/// Builds a report entry from one stored request: priced per request and attributed to its
/// account, with unknown splits preserved.
pub(super) fn ledger_entry(settings: &ServerSettings, row: &StoredUsageRequest) -> Entry {
    let (price, resolved_model) = price_row(settings, row);
    let reported_cost = row
        .reported_cost
        .filter(|cost| cost.is_finite() && *cost >= 0.0);
    let (tokens, unknown, reasoning) = row_tokens(row);
    Entry {
        day: row.day.clone(),
        model: resolved_model.unwrap_or_else(|| "unknown".to_owned()),
        tier: row.tier.clone(),
        tokens,
        unknown,
        reasoning,
        reported_cost,
        reported_currency: reported_cost
            .map(|_| currency_or_default(row.reported_currency.as_deref())),
        priced: true,
        estimated_cost: price.estimated_cost,
        estimated_currency: if price.estimated_cost.is_some() {
            price.cost_currency
        } else {
            None
        },
        estimated_split: price.cost_split,
        rate_source: Some(price.pricing_source.to_owned()),
        rate_version: price.rate_version,
        account: Some(row.account.clone()),
    }
}

impl UsageCenter {
    /// Request-level usage rows for reconciliation, newest first, paginated by `before`.
    pub fn request_page(
        &self,
        store: &crate::store::Store,
        settings: &ServerSettings,
        days: Option<u32>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<UsageRequestPage> {
        let since = days.map(period_start);
        let limit = limit.unwrap_or(100).clamp(1, 500) as usize;
        let mut total = 0usize;
        let mut context = 0usize;
        let mut attribution_only = 0usize;
        let mut unreconciled = 0usize;
        let mut unknown_model = 0usize;
        let mut unpriced = 0usize;
        let mut eligible = 0usize;
        let mut page: std::collections::VecDeque<UsageRequestRow> =
            std::collections::VecDeque::new();
        for row in store.effective_usage_requests_iter(since.as_deref()) {
            let row = row?;
            total = total.saturating_add(1);
            let mapped = request_row(settings, &row);
            if mapped.operation == "context" {
                context += 1;
            }
            if mapped.operation == "billable" && !mapped.billable {
                attribution_only += 1;
            }
            if mapped.overlap == "unreconciled" {
                unreconciled += 1;
            }
            if mapped.operation == "billable" && mapped.model.is_none() {
                unknown_model += 1;
            }
            if mapped.operation == "billable"
                && mapped.pricing_source == "unpriced"
                && mapped.total_tokens.is_some_and(|tokens| tokens > 0)
            {
                unpriced += 1;
            }
            if before.is_none_or(|before| mapped.id < before) {
                eligible = eligible.saturating_add(1);
                page.push_back(mapped);
                if page.len() > limit {
                    page.pop_front();
                }
            }
        }
        let next_before = if eligible > limit {
            page.front().map(|row| row.id)
        } else {
            None
        };
        let mut mapped: Vec<UsageRequestRow> = page.into_iter().collect();
        mapped.sort_by_key(|row| std::cmp::Reverse(row.id));
        let mut coverage: Vec<String> = Vec::new();
        if context > 0 {
            coverage.push(format!(
                "{context} context-occupancy readings are listed for reference and never add billable tokens."
            ));
        }
        if attribution_only > 0 {
            coverage.push(format!(
                "{attribution_only} requests are counted under another source (parent request, local history or account billing) and shown once."
            ));
        }
        if unreconciled > 0 {
            coverage.push(format!(
                "{unreconciled} requests have an unreconciled parent/worker overlap; both sides are counted."
            ));
        }
        if unknown_model > 0 {
            coverage.push(format!(
                "{unknown_model} requests were recorded without a resolved model; their model attribution is unavailable."
            ));
        }
        if unpriced > 0 {
            coverage.push(format!(
                "{unpriced} requests have no reported cost and no applicable rate; they are unpriced, not free."
            ));
        }
        Ok(UsageRequestPage {
            requests: mapped,
            total: u32::try_from(total).unwrap_or(u32::MAX),
            next_before,
            coverage,
        })
    }
}

/// Validates a `before` cursor from the query string.
pub fn parse_cursor(raw: Option<&str>) -> Result<Option<i64>> {
    raw.map(|text| {
        text.trim()
            .parse::<i64>()
            .map_err(|_| CoreError::Invalid("`before` must be a number.".into()))
    })
    .transpose()
}
