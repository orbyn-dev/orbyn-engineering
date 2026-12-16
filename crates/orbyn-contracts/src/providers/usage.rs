//! Token usage, prices and engine limit windows.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
wire! {
/// Estimated dollars by token type.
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
    /// `None` when this tier has no configured price.
    pub estimated_cost: Option<f64>,
}
}
wire! {
pub struct ModelUsage {
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// `None` when no tier of this model has a configured price.
    pub estimated_cost: Option<f64>,
    /// The priced part of `estimated_cost`, by token type.
    #[serde(default)]
    pub cost_split: Option<TokenCosts>,
    #[serde(default)]
    pub tiers: Vec<TierUsage>,
    /// Tokens in tiers with no configured price, left out of the estimate.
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
    /// The priced part of this day. `None` when nothing that day has a price.
    #[serde(default)]
    pub estimated_cost: Option<f64>,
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
    /// Billed amount in cents reported by the engine's account API for this period, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub billed_cents: Option<i64>,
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
