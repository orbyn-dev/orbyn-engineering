//! Always-On Crew Observations and Single-Owner Runner Leases wire types.
//! Observations are strictly deduplicated per `(project_id, dedup_key)` and never
//! auto-start an agent or enqueue a prompt.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum AlwaysOnObservationKind {
    CiFailure,
    IssueTriage,
    DesignDrift,
    DependencyCompat,
    PerfRegression,
    FlakyTest,
    StalePr,
}
}

impl AlwaysOnObservationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CiFailure => "ci_failure",
            Self::IssueTriage => "issue_triage",
            Self::DesignDrift => "design_drift",
            Self::DependencyCompat => "dependency_compat",
            Self::PerfRegression => "perf_regression",
            Self::FlakyTest => "flaky_test",
            Self::StalePr => "stale_pr",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "ci_failure" => Some(Self::CiFailure),
            "issue_triage" => Some(Self::IssueTriage),
            "design_drift" => Some(Self::DesignDrift),
            "dependency_compat" => Some(Self::DependencyCompat),
            "perf_regression" => Some(Self::PerfRegression),
            "flaky_test" => Some(Self::FlakyTest),
            "stale_pr" => Some(Self::StalePr),
            _ => None,
        }
    }
}

wire_enum! {
pub enum AlwaysOnObservationStatus {
    Open,
    Resolved,
    UnknownCoverage,
    Dismissed,
}
}

impl AlwaysOnObservationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
            Self::UnknownCoverage => "unknown_coverage",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "open" => Some(Self::Open),
            "resolved" => Some(Self::Resolved),
            "unknown_coverage" => Some(Self::UnknownCoverage),
            "dismissed" => Some(Self::Dismissed),
            _ => None,
        }
    }
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct AlwaysOnObservation {
    pub id: String,
    pub project_id: String,
    pub kind: AlwaysOnObservationKind,
    pub source_key: String,
    pub revision: String,
    pub dedup_key: String,
    pub summary: String,
    pub affected_decision_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
    pub status: AlwaysOnObservationStatus,
    pub first_seen_at: String,
    pub last_seen_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resolved_at: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordObservationRequest {
    pub kind: AlwaysOnObservationKind,
    pub source_key: String,
    pub revision: String,
    pub dedup_key: String,
    pub summary: String,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status: Option<AlwaysOnObservationStatus>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct RunnerLease {
    pub project_id: String,
    pub job_key: String,
    pub owner_host: String,
    pub lease_token: String,
    pub acquired_at: String,
    pub expires_at: String,
    pub stuck_deadline_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcquireRunnerLeaseRequest {
    pub job_key: String,
    pub owner_host: String,
    pub ttl_secs: u64,
    pub stuck_timeout_secs: u64,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct RunnerLeaseSummary {
    pub project_id: String,
    pub job_key: String,
    pub owner_host: String,
    pub acquired_at: String,
    pub expires_at: String,
    pub stuck_deadline_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct AlwaysOnState {
    pub project_id: String,
    pub observations: Vec<AlwaysOnObservation>,
    pub runner_leases: Vec<RunnerLeaseSummary>,
}
}
