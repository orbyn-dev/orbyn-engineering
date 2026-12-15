//! Wire types for Private security review: explicit, person-only scoped reviews
//! stored in owner-only local storage, separate from shared Activity, Memory,
//! threads, runs and search.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Severity level of a private security review finding.
pub enum SecurityFindingSeverity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}
}

wire_enum! {
/// Owner's local disposition on a private security review finding.
pub enum SecurityFindingDisposition {
    Open,
    Dismissed,
}
}

wire_enum! {
/// Completion state of a private security review report.
pub enum SecurityReviewStatus {
    Completed,
    Partial,
    Cancelled,
    Unavailable,
}
}

wire! {
/// `POST /api/projects/{id}/security-reviews/preview` body.
#[serde(deny_unknown_fields)]
pub struct SecurityReviewScopeRequest {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub selected_paths: Vec<String>,
}
}

wire! {
/// A changed file omitted from a private security review, with the explicit reason.
pub struct SecurityReviewOmittedFile {
    pub path: String,
    pub reason: String,
}
}

wire! {
/// Exact redacted preview of one selected changed text file.
pub struct SecurityReviewPreviewFile {
    pub path: String,
    pub redacted_preview: String,
    pub redacted_count: usize,
}
}

wire! {
/// Exact preview and disclosure returned before a person confirms a private security review.
pub struct SecurityReviewPreview {
    pub project_id: String,
    pub project_name: String,
    pub base_ref: String,
    pub head_sha: String,
    pub available_files: Vec<String>,
    pub selected_files: Vec<SecurityReviewPreviewFile>,
    pub omitted_files: Vec<SecurityReviewOmittedFile>,
    pub provider_name: String,
    pub model_name: String,
    pub destination_summary: String,
    pub retention_terms: String,
    pub cost_estimate: Option<String>,
    pub snapshot_digest: String,
}
}

wire! {
/// `POST /api/projects/{id}/security-reviews` body.
#[serde(deny_unknown_fields)]
pub struct StartSecurityReviewRequest {
    pub project_id: String,
    pub selected_paths: Vec<String>,
    pub snapshot_digest: String,
    pub confirmed: bool,
    pub idempotency_key: String,
}
}

wire! {
/// One finding in a private security review report.
pub struct SecurityReviewFinding {
    pub id: String,
    pub severity: SecurityFindingSeverity,
    pub title: String,
    pub impact: String,
    pub path: String,
    pub line: Option<u32>,
    pub redacted_evidence: String,
    pub confidence: String,
    pub suggested_fix: String,
    pub source: String,
    pub disposition: SecurityFindingDisposition,
}
}

wire! {
/// Full owner-only private security review report.
pub struct SecurityReviewReport {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub reviewed_head_sha: String,
    pub current_head_sha: Option<String>,
    pub stale: bool,
    pub provider_name: String,
    pub model_name: String,
    pub created_at: String,
    pub retention_days: u32,
    pub status: SecurityReviewStatus,
    pub reviewed_files: Vec<String>,
    pub omitted_files: Vec<SecurityReviewOmittedFile>,
    pub findings: Vec<SecurityReviewFinding>,
    pub summary: String,
}
}

wire! {
/// Compact list item for `GET /api/projects/{id}/security-reviews`.
pub struct SecurityReviewSummary {
    pub id: String,
    pub project_id: String,
    pub reviewed_head_sha: String,
    pub status: SecurityReviewStatus,
    pub created_at: String,
    pub finding_count: usize,
    pub stale: bool,
}
}

wire! {
/// `PATCH /api/projects/{id}/security-reviews/{report_id}/findings/{finding_id}` body.
#[serde(deny_unknown_fields)]
pub struct UpdateFindingDispositionRequest {
    pub disposition: SecurityFindingDisposition,
}
}
