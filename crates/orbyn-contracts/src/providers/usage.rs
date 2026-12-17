//! Token usage, prices and engine limit windows.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

fn is_zero(value: &u64) -> bool {
    *value == 0
}
wire! {
/// Estimated dollars by token type.
#[derive(Default)]
pub struct TokenCosts {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}
}

wire! {
/// One service tier of a model, as its history records it.
pub struct TierUsage {
    /// `standard`, `fast`, `priority`, `batch`, `flex` or `other`.
    pub tier: String,
    pub tokens: u64,
    /// Rate-card estimate for this tier. `None` when this tier has no configured price.
    pub estimated_cost: Option<f64>,
    /// Provider-reported cost for this tier, separate from the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reported_cost: Option<f64>,
}
}
wire! {
pub struct ModelUsage {
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Rate-card estimate for tokens with no provider-reported cost. `None` when no
    /// priced token has a configured rate. Provider-reported cost is never added here.
    pub estimated_cost: Option<f64>,
    /// Provider-reported cost for this model's requests, when the provider reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reported_cost: Option<f64>,
    /// Currency of `reported_cost`, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reported_currency: Option<String>,
    /// Currency of `estimated_cost` (the rate card's currency), when priced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cost_currency: Option<String>,
    /// Where the priced part came from: `reported`, `rate_card`, `built_in`, `free`,
    /// `mixed` (both reported and estimated) or `unpriced`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pricing_source: Option<String>,
    /// Effective date/version of the rate card used for `estimated_cost`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rate_version: Option<String>,
    /// Cost totals split by currency, so different currencies are never added together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<CurrencyUsage>>")]
    pub costs_by_currency: Vec<CurrencyUsage>,
    /// Reasoning tokens reported for this model. They are inside `output_tokens` when
    /// `reasoning_in_output` is true and are never added to it again.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<u64>")]
    pub reasoning_tokens: u64,
    /// True when `reasoning_tokens` is a subset of `output_tokens`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub reasoning_in_output: bool,
    /// Tokens whose input/output/cache split is unknown. They are never treated as input
    /// and cannot be priced from a rate card.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<u64>")]
    pub unknown_tokens: u64,
    /// The priced part of `estimated_cost`, by token type.
    #[serde(default)]
    pub cost_split: Option<TokenCosts>,
    #[serde(default)]
    pub tiers: Vec<TierUsage>,
    /// Tokens in tiers with no configured price and no reported cost, left out of the
    /// estimate (including unknown-split tokens).
    #[serde(default)]
    pub unpriced_tokens: u64,
    /// This model's daily tokens in the period, oldest first.
    #[serde(default)]
    pub days: Vec<DailyUsage>,
}
}

wire! {
pub struct DailyUsage {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub tokens: u64,
    /// Rate-card estimate for this day. `None` when nothing that day has a table price.
    #[serde(default)]
    pub estimated_cost: Option<f64>,
    /// Provider-reported cost for this day, separate from the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reported_cost: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cost_currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reported_currency: Option<String>,
}
}

wire! {
/// Cost totals for one currency, kept separate so currencies are never added together.
pub struct CurrencyUsage {
    pub currency: String,
    pub tokens: u64,
    #[serde(default)]
    pub estimated_cost: Option<f64>,
    #[serde(default)]
    pub reported_cost: Option<f64>,
}
}

wire! {
/// One account (provider instance or connection alias) inside an engine family.
pub struct AccountUsage {
    pub account: String,
    pub tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    #[serde(default)]
    pub reasoning_tokens: u64,
    #[serde(default)]
    pub unknown_tokens: u64,
    #[serde(default)]
    pub unpriced_tokens: u64,
    #[serde(default)]
    pub estimated_cost: Option<f64>,
    #[serde(default)]
    pub reported_cost: Option<f64>,
    #[serde(default)]
    pub cost_currency: Option<String>,
    #[serde(default)]
    pub reported_currency: Option<String>,
    #[serde(default)]
    pub costs_by_currency: Vec<CurrencyUsage>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub coverage: Vec<String>,
}
}

wire! {
pub struct EngineUsage {
    pub engine: String,
    /// `scanned`, or `no_history` when this machine has none.
    pub status: String,
    pub files_scanned: u32,
    pub files_skipped: u32,
    /// The folder this engine's history is read from, `~/` for a folder under the person's
    /// home. Empty when there is no local history to name.
    #[serde(default)]
    pub history_path: Option<String>,
    pub models: Vec<ModelUsage>,
    pub days: Vec<DailyUsage>,
    /// Rate-card estimate over the period (no provider-reported cost mixed in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub estimated_cost: Option<f64>,
    /// Provider-reported cost over the period, separate from the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reported_cost: Option<f64>,
    /// Currency of `estimated_cost` when every priced request uses one currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cost_currency: Option<String>,
    /// Currency of `reported_cost` when every reported charge uses one currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reported_currency: Option<String>,
    /// Cost totals split by currency; a currency is never added to another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<CurrencyUsage>>")]
    pub costs_by_currency: Vec<CurrencyUsage>,
    /// Tokens in tiers with no configured price and no reported cost.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<u64>")]
    pub unpriced_tokens: u64,
    /// Tokens whose input/output/cache split is unknown (never counted as input).
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<u64>")]
    pub unknown_tokens: u64,
    /// Reasoning tokens; a subset of `output_tokens` when the provider reports them inside it.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<u64>")]
    pub reasoning_tokens: u64,
    /// Separate account/connection rows inside this engine family.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<AccountUsage>>")]
    pub accounts: Vec<AccountUsage>,
    /// Requests already counted under another source, shown once and not added to totals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<UsageContribution>>")]
    pub contributions: Vec<UsageContribution>,
    /// Coverage and caveats for this engine's figures: overlapping sources, partial
    /// history, unknown attribution and estimates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub coverage: Vec<String>,
    /// Billed amount in cents reported by the engine's account API for this period, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub billed_cents: Option<i64>,
}
}

wire! {
/// A request counted once under another source (a parent request, local history or account
/// billing), shown as a contribution rather than added to totals again.
pub struct UsageContribution {
    pub request_key: String,
    #[serde(default)]
    pub parent_key: Option<String>,
    pub account: String,
    #[serde(default)]
    pub model: Option<String>,
    pub tokens: u64,
    /// `included_in_parent`, `included_in_history` or `included_in_account`.
    pub relation: String,
}
}

wire! {
/// One billable usage event with its request identity, canonical counters and cost evidence.
pub struct UsageRequestRow {
    pub id: i64,
    /// Stable identity used to deduplicate the same request across frames, retries and
    /// imported history.
    pub request_key: String,
    #[serde(default)]
    pub workspace: Option<String>,
    /// Connection or account alias (a provider instance id, or the engine's own id).
    pub account: String,
    /// Harness/engine family, such as `claude` or `codex`.
    pub harness: String,
    /// Actual backend serving the request when known.
    #[serde(default)]
    pub backend: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub runtime_version: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub bot: Option<String>,
    pub attempt: u32,
    #[serde(default)]
    pub request_id: Option<String>,
    pub sequence: u32,
    pub at: String,
    pub day: String,
    /// Where the event was observed: `provider_response`, `stream_final`,
    /// `history_scan`, `run_usage` or `device_import`.
    pub evidence: String,
    /// `user`, `background`, `title`, `compaction`, `overhead` or `unknown`.
    pub activity: String,
    #[serde(default)]
    pub model: Option<String>,
    pub tier: String,
    /// Uncached input tokens. `null` when the provider did not report the split.
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub cache_read_tokens: Option<u64>,
    #[serde(default)]
    pub cache_write_tokens: Option<u64>,
    /// Provider prompt count, including cached input when the provider counts it so.
    #[serde(default)]
    pub prompt_tokens: Option<u64>,
    #[serde(default)]
    pub reasoning_tokens: Option<u64>,
    /// True when `reasoning_tokens` is inside `output_tokens`.
    pub reasoning_in_output: bool,
    /// Canonical billable total; `null` when it cannot be known.
    #[serde(default)]
    pub total_tokens: Option<u64>,
    /// `increment`, `cumulative` or `replacement`.
    pub semantics: String,
    /// `billable` or `context`. Context readings never add billable evidence.
    pub operation: String,
    #[serde(default)]
    pub reported_cost: Option<f64>,
    #[serde(default)]
    pub reported_currency: Option<String>,
    /// Rate-card estimate for this request. `None` when reported cost replaces it or no
    /// rate applies.
    #[serde(default)]
    pub estimated_cost: Option<f64>,
    #[serde(default)]
    pub cost_currency: Option<String>,
    /// `reported`, `rate_card`, `built_in`, `free` or `unpriced`.
    pub pricing_source: String,
    #[serde(default)]
    pub rate_version: Option<String>,
    #[serde(default)]
    pub parent_key: Option<String>,
    /// `none`, `included_in_parent`, `includes_children`, `included_in_history` or
    /// `unreconciled`.
    pub overlap: String,
    /// True when this row contributes to measured totals. Attribution-only rows
    /// (context readings, included child/history rows, superseded snapshots) are false.
    pub billable: bool,
}
}

wire! {
/// `GET /api/usage/requests`: request-level usage rows for reconciliation, newest first.
pub struct UsageRequestPage {
    pub requests: Vec<UsageRequestRow>,
    /// Rows matching the filter before pagination.
    pub total: u32,
    /// Pass as `before` to read the next page; `null` when this is the last page.
    #[serde(default)]
    pub next_before: Option<i64>,
    /// Coverage caveats for the listed rows (overlaps, partial history, unknown attribution).
    #[serde(default)]
    pub coverage: Vec<String>,
}
}

wire! {
/// One session's (thread's) readings, aggregated from its effective request rows. Context
/// occupancy is the thread's current prompt fill and is separate from cumulative usage.
pub struct UsageSessionRow {
    pub thread_id: String,
    pub project_id: String,
    pub title: String,
    /// Crew bot name when the thread is a Crew worker.
    #[serde(default)]
    pub bot: Option<String>,
    /// Engine families with billable requests in this session, joined with `, `.
    pub engine: String,
    /// Connection or account aliases with billable requests, joined with `, `.
    pub account: String,
    /// Engine session ids observed for the session, joined with `, `.
    #[serde(default)]
    pub session: Option<String>,
    /// Distinct turns (runs) with billable request rows; `null` when the session has runs
    /// but no request-level usage (so turns are unknown rather than zero).
    #[serde(default)]
    pub turns: Option<u32>,
    /// Completed steps: one per effective billable request row; `null` when unknown.
    #[serde(default)]
    pub steps: Option<u32>,
    /// Tokens across every billable request so far, including cache reads and output; `null`
    /// when no request reported a total.
    #[serde(default)]
    pub cumulative_tokens: Option<u64>,
    #[serde(default)]
    pub uncached_input_tokens: Option<u64>,
    #[serde(default)]
    pub cache_read_tokens: Option<u64>,
    #[serde(default)]
    pub cache_write_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    /// Cache reads ÷ (uncached input + cache reads + cache writes) over the known rows.
    #[serde(default)]
    pub cache_hit: Option<f64>,
    /// Billable requests whose token split was unknown; their totals still count when reported.
    pub unknown_requests: u32,
    /// Timed output tokens ÷ matching decode seconds, from the first and last cumulative
    /// snapshot of a run; `null` when no run carries timing evidence.
    #[serde(default)]
    pub speed_tokens_per_second: Option<f64>,
    /// Current context occupancy from the thread's latest usage reading; current, not cumulative.
    #[serde(default)]
    pub context_used_tokens: Option<u64>,
    #[serde(default)]
    pub context_window_tokens: Option<u64>,
    #[serde(default)]
    pub context_percent: Option<f64>,
    /// Latest request time, or the latest run start when no request row exists.
    pub last_at: String,
    /// The thread has not started: measured zero turns and tokens, not missing data.
    pub measured_zero: bool,
    /// The thread has runs but no billable usage was reported; readings stay Unknown, not zero.
    pub unknown: bool,
}
}

wire! {
/// `GET /api/usage/sessions`: per-session cumulative usage, context occupancy and timing.
pub struct UsageSessionPage {
    pub sessions: Vec<UsageSessionRow>,
    /// Coverage caveats for the listed sessions (overlaps, unknown splits, unavailable timing).
    #[serde(default)]
    pub coverage: Vec<String>,
}
}

wire! {
pub struct DeviceUsageSummary {
    pub device_id: String,
    pub device_name: String,
    pub os: String,
    pub is_self: bool,
    pub scanned_at: String,
    pub total_tokens: u64,
    pub total_cost: Option<f64>,
    #[serde(default)]
    pub engines: Vec<String>,
}
}

wire! {
pub struct UsageReport {
    /// Stable for this machine.
    pub host_id: String,
    pub scanned_at: String,
    pub engines: Vec<EngineUsage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<DeviceUsageSummary>>")]
    pub devices: Vec<DeviceUsageSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selected_device: Option<String>,
}
}

wire! {
/// How far one engine's history scan has got.
pub struct EngineScanProgress {
    pub engine: String,
    /// Files counted so far, read or skipped.
    pub files_done: u32,
    /// Files found. 0 until the engine's files are listed, and for an engine with no history.
    pub files_total: u32,
}
}

wire! {
/// `GET /api/usage/scan`: the scan behind the usage read, while it runs.
pub struct UsageScanProgress {
    pub running: bool,
    /// Every scanned engine, in the report's order. After a scan, done equals total.
    pub engines: Vec<EngineScanProgress>,
}
}

wire! {
pub struct EngineLimits {
    pub engine: String,
    pub checked_at: String,
    /// The engine's own report, which it gives without Orbyn reading a credential.
    pub limits: Value,
    /// The same report in one shape. Empty when the shape is unknown.
    #[serde(default)]
    pub windows: Vec<LimitWindow>,
    /// The subscription plan, when the engine names it.
    #[serde(default)]
    pub plan: Option<String>,
    /// Billed amount in cents reported by the engine for the current billing period, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub billed_cents: Option<i64>,
    /// Non-secret SHA-256 credential fingerprint for deduplicating pooled accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub credential_fingerprint: Option<String>,
    /// Whether this account has a zero spend cap configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub zero_spend_cap: Option<bool>,
    /// Whether these limits are retained from the last known good fetch after an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub retained_last_good: Option<bool>,
}
}

wire! {
pub struct LimitWindow {
    /// The engine's window ID; Codex uses `primary` and `secondary`.
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    pub window_minutes: Option<u64>,
    pub resets_at: Option<String>,
    /// `"session" | "weekly" | "monthly" | "other"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub provider_ids: Option<Vec<String>>,
}
}

wire! {
/// One number per window: the most used engine, since that one stops first.
pub struct PooledWindow {
    pub label: String,
    pub window_minutes: Option<u64>,
    pub used_percent: f64,
    /// The soonest reset among the engines counted.
    pub resets_at: Option<String>,
    pub engines: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account_count: Option<u32>,
}
}

wire! {
pub struct LimitsOverview {
    pub pooled: Vec<PooledWindow>,
    pub engines: Vec<EngineLimits>,
    /// Engines with no report, with why.
    pub unavailable: Vec<LimitsUnavailable>,
}
}

wire! {
pub struct LimitsUnavailable {
    pub engine: String,
    pub reason: String,
}
}

wire! {
/// One redeemable Claude reset credit option (`cedar_ember`).
pub struct ResetCreditOption {
    pub credit_id: String,
    pub label: String,
    pub description: String,
    pub available_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expires_at: Option<String>,
}
}

wire! {
/// Available Claude reset credits (`cedar_ember`).
#[derive(Default)]
pub struct ResetCredits {
    pub available_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_credit_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ResetCreditOption>>")]
    pub options: Vec<ResetCreditOption>,
}
}

wire! {
/// Request to redeem one Claude reset credit.
pub struct ConsumeResetCreditRequest {
    pub credit_id: String,
    pub request_id: String,
}
}

wire! {
/// Outcome of redeeming one Claude reset credit.
pub struct ConsumeResetCreditResponse {
    pub outcome: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message: Option<String>,
}
}
