//! Pure, IO-free Autonomous Engineering Maintenance policy and job identity types.

use orbyn_redaction::Redactor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub mod engine;
#[cfg(test)]
mod tests;
pub use engine::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MaintenanceMode {
    #[default]
    Off,
    Observe,
    Autonomous,
    Continuous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MaintenanceWorkflow {
    #[default]
    Counterexamples,
    BugImmunity,
    FutureStateSimulator,
    IntentDebugger,
    ComplexityReduction,
    TimeMachine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaintenancePolicy {
    pub project_trusted: bool,
    pub mode: MaintenanceMode,
    pub enabled_workflows: BTreeSet<MaintenanceWorkflow>,
    pub allowed_paths: BTreeSet<String>,
    pub allowed_tools: BTreeSet<String>,
    pub allowed_roles: BTreeSet<String>,
    pub approved_runner_digest: Option<String>,
    pub max_concurrency: u32,
    pub time_budget_secs: u32,
    pub cost_budget_cents: u32,
    pub quiet_hours_utc: Option<(u8, u8)>,
    pub continuous_interval_secs: Option<u32>,
    pub paused: bool,
    pub revoked: bool,
}

impl MaintenancePolicy {
    /// Validates policy bounds, quiet hours, secrets/control chars, and path safety.
    pub fn validate(&self) -> Result<(), &'static str> {
        let cont = self.mode == MaintenanceMode::Continuous;
        let zero =
            self.max_concurrency == 0 || self.time_budget_secs == 0 || self.cost_budget_cents == 0;
        if matches!(self.quiet_hours_utc, Some((s, e)) if s >= 24 || e >= 24 || s == e)
            || self.continuous_interval_secs == Some(0)
            || (cont && self.continuous_interval_secs.is_none())
            || (self.mode != MaintenanceMode::Off && zero)
        {
            return Err("invalid policy bounds");
        }
        let safe = |t: &str| valid_text(t) && Redactor::locked().spans(t).is_empty();
        let ok = |s: &BTreeSet<String>| s.len() <= 64 && s.iter().all(|t| safe(t));
        if self.allowed_paths.iter().any(|p| {
            p.starts_with(['/', '\\'])
                || p.contains(':')
                || p.split(['/', '\\']).any(|s| s.trim() == "..")
        }) || !ok(&self.allowed_paths)
            || !ok(&self.allowed_tools)
            || !ok(&self.allowed_roles)
            || self.approved_runner_digest.iter().any(|t| !safe(t))
        {
            return Err("invalid policy path, allowlist, or digest");
        }
        Ok(())
    }

    /// Deterministic canonical SHA-256 hex digest of this policy.
    pub fn policy_version(&self) -> String {
        digest_json(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum TriggerOrigin {
    UserCorrection,
    ConfirmedFix,
    StorageChange,
    DependencyChange,
    FeatureCompleted,
    ReproducibleRegression,
    ScheduledRevalidation,
    RepairOutcome { parent_job_id: String },
    VerifierOutcome { parent_job_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum RequestedAction {
    ObserveCheck,
    ProvisionalCounterexample {
        is_calibration: bool,
        schema_valid: bool,
        digest_verified: bool,
    },
    IsolatedRepair {
        feature_key: String,
    },
    IndependentVerify {
        repair_bot_id: String,
        verifier_bot_id: String,
    },
    PermanentPolicyChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JobIdentityInput {
    pub project_id: String,
    pub workflow: MaintenanceWorkflow,
    pub source_revision: String,
    pub trigger_evidence_digest: String,
    pub policy_version: String,
    #[serde(default)]
    pub schedule_bucket: Option<String>,
}

/// Computes the deterministic SHA-256 durable job key for duplicate event coalescing.
pub fn compute_job_key(input: &JobIdentityInput) -> String {
    digest_json(input)
}
pub(crate) fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn digest_json<T: Serialize>(value: &T) -> String {
    let d = Sha256::digest(serde_json::to_vec(value).expect("JSON"));
    d.iter().map(|b| format!("{b:02x}")).collect()
}
