//! Optional organization billing reconciliation wire types.
//!
//! Organization billing credentials are optional, stored separately from ordinary chat/engine
//! credentials, and never returned over any API route. Organization statements are strictly
//! separated from local rate-card estimates and never allocated to individual bots.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// Capability declaration for a provider's organization billing reconciliation support.
pub struct OrgBillingProviderSupport {
    /// Canonical provider identifier (for example `openai`, `anthropic`, `deepseek`, `pi`).
    pub provider: String,
    /// True only when the provider exposes an organization billing/usage API that Orbyn supports.
    pub supported: bool,
    /// `"supported"` or `"unsupported"`.
    pub status: String,
    /// Plain explanation of support or why organization billing is unavailable for this provider.
    pub reason: String,
    /// Organization billing endpoints queried when supported (empty when unsupported).
    #[serde(default)]
    pub api_endpoints: Vec<String>,
}
}

wire! {
/// Stored metadata for an optional organization billing connection. Never carries any secret.
pub struct OrgBillingConnection {
    /// Canonical provider identifier (`openai` or `anthropic`).
    pub provider: String,
    /// `"connected"`, `"disconnected"`, `"keychain_unavailable"`, `"keychain_blocked"`,
    /// `"keychain_access_denied"`, `"keychain_failed"`, `"missing_key"`, `"binding_mismatch"`,
    /// `"corrupt_metadata"`, or `"unsupported"`.
    pub status: String,
    /// Optional human-readable status message (for example recovery guidance when metadata is corrupt).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message: Option<String>,
    /// Optional provider organization identifier (for example OpenAI `org-...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub org_id: Option<String>,
    /// Optional human-readable label for this billing connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    /// Optional custom API origin (`https://`, or `http://` for loopback hosts only), primarily for proxies or testing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_url: Option<String>,
    /// RFC 3339 UTC timestamp when this connection was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connected_at: Option<String>,
    /// RFC 3339 UTC timestamp of the last successful reconciliation sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_synced_at: Option<String>,
}
}

wire! {
/// `GET /api/usage/billing/org`: current optional org billing connections and provider capability
/// declarations. Never contains admin API keys.
pub struct OrgBillingOverview {
    pub connections: Vec<OrgBillingConnection>,
    pub providers: Vec<OrgBillingProviderSupport>,
}
}

/// `PUT /api/usage/billing/org/{provider}` request body. The admin API key is stored only in
/// the OS keychain under a separate org-billing namespace and never returned; `Debug` redacts
/// `admin_api_key`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct OrgBillingConnectRequest {
    /// Separate provider admin API key with organization usage/cost read permissions.
    pub admin_api_key: String,
    /// Optional provider organization id (`OpenAI-Organization` header when set for OpenAI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub org_id: Option<String>,
    /// Optional display label for this organization billing connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    /// Optional custom API base URL (`https://`, or `http://` for loopback hosts only, no embedded credentials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_url: Option<String>,
}

impl std::fmt::Debug for OrgBillingConnectRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrgBillingConnectRequest")
            .field("admin_api_key", &"[REDACTED]")
            .field("org_id", &self.org_id)
            .field("label", &self.label)
            .field("base_url", &self.base_url)
            .finish()
    }
}

wire! {
/// `DELETE /api/usage/billing/org/{provider}` response.
pub struct OrgBillingDisconnectResponse {
    pub provider: String,
    pub disconnected: bool,
}
}

wire! {
/// Monetary amount in one explicit currency. Different currencies are never summed together.
#[derive(Default)]
pub struct OrgCurrencyAmount {
    /// ISO currency code in uppercase (for example `USD`).
    pub currency: String,
    /// Amount in major currency units.
    pub amount: f64,
}
}

wire! {
/// One reconciliation bucket (`matched`, `unmatched_external`, or `delayed`).
#[derive(Default)]
pub struct OrgReconciliationBucket {
    /// Total tokens in this reconciliation bucket.
    pub tokens: u64,
    /// Monetary amounts split by currency.
    #[serde(default)]
    pub costs_by_currency: Vec<OrgCurrencyAmount>,
}
}

wire! {
/// Local measured usage summary for the provider & UTC window. Kept strictly separate from
/// provider organization statements.
#[derive(Default)]
pub struct OrgLocalUsageSummary {
    /// Total local billable tokens from `usage_requests` in the window.
    pub tokens: u64,
    /// Number of local billable request rows included.
    pub request_count: u32,
    /// Local rate-card estimated costs split by currency (never includes org statement amounts).
    #[serde(default)]
    pub estimated_costs_by_currency: Vec<OrgCurrencyAmount>,
    /// Local provider-reported request costs split by currency, when present on local rows.
    #[serde(default)]
    pub reported_costs_by_currency: Vec<OrgCurrencyAmount>,
}
}

wire! {
/// Provider organization statement summary for the UTC window. Kept strictly separate from local
/// estimates and never attributed to individual bots.
#[derive(Default)]
pub struct OrgProviderStatementSummary {
    /// Total organization tokens reported by the provider billing API.
    pub tokens: u64,
    /// Organization input tokens reported by the provider billing API.
    pub input_tokens: u64,
    /// Organization output tokens reported by the provider billing API.
    pub output_tokens: u64,
    /// Organization cached input tokens reported by the provider billing API.
    pub cache_read_tokens: u64,
    /// Organization cache creation tokens reported by the provider billing API.
    pub cache_write_tokens: u64,
    /// Organization billed costs split by currency.
    #[serde(default)]
    pub costs_by_currency: Vec<OrgCurrencyAmount>,
    /// Number of usage API pages fetched.
    pub usage_pages_fetched: u32,
    /// Number of cost API pages fetched.
    pub cost_pages_fetched: u32,
}
}

wire! {
/// Per-UTC-day reconciliation breakdown for a provider & window.
pub struct OrgReconciliationDay {
    /// UTC calendar day (`YYYY-MM-DD`).
    pub day: String,
    /// True when this UTC day falls within the provider's reporting lag window.
    pub within_reporting_delay: bool,
    pub local_tokens: u64,
    pub org_tokens: u64,
    pub matched: OrgReconciliationBucket,
    pub unmatched_external: OrgReconciliationBucket,
    pub delayed: OrgReconciliationBucket,
}
}

wire! {
/// `GET /api/usage/billing/org/{provider}/reconcile`: UTC-aligned reconciliation between local
/// measured usage (`usage_requests`) and provider organization billing statements.
pub struct OrgBillingReconciliationReport {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub org_id: Option<String>,
    /// Window start, inclusive (RFC 3339 UTC).
    pub since: String,
    /// Window end, exclusive (RFC 3339 UTC).
    pub until: String,
    /// When reconciliation was computed (RFC 3339 UTC).
    pub reconciled_at: String,
    /// Local measured usage summary (never mixed with org statement amounts).
    pub local_summary: OrgLocalUsageSummary,
    /// Provider organization statement summary (org-wide, never attributed to a bot).
    pub org_statement: OrgProviderStatementSummary,
    /// Local usage aligned with provider org reporting.
    pub matched: OrgReconciliationBucket,
    /// Provider org usage/spend exceeding local records (external usage or teammates).
    pub unmatched_external: OrgReconciliationBucket,
    /// Recent local usage not yet reflected in provider org reporting (delayed, not missing).
    pub delayed: OrgReconciliationBucket,
    /// Per-UTC-day reconciliation buckets.
    #[serde(default)]
    pub days: Vec<OrgReconciliationDay>,
    /// Explicit caveats (separation from local estimates, no bot attribution, lag notes).
    #[serde(default)]
    pub caveats: Vec<String>,
}
}
