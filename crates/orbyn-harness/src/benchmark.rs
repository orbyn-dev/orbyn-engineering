//! Paired benchmark harness contract, frozen synthetic corpus, independent
//! blinded grader, stratified task-cluster bootstrap evaluator, and sanitized
//! reproduction record export.
//!
//! Pure Rust with zero network, filesystem, or storage dependencies.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::benchmark_eval::{
    ComparisonVerdict, ConfidenceInterval, DecisionThresholds, PairedComparisonReport,
    RecordedTrial, TrialProvenance, evaluate_paired_comparison,
};
use crate::provider::ProviderProtocol;

/// Runtime under test in a paired benchmark comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    OrbynHarness,
    PiRuntime,
    DeepSeekHarness,
}

/// Experimental pairing mode for a runtime profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunComparisonMode {
    Matched,
    NativeDefault,
}

/// Pinned execution profile for a benchmark trial.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RuntimeProfile {
    pub runtime_kind: RuntimeKind,
    pub comparison_mode: RunComparisonMode,
    pub runtime_commit: String,
    pub protocol_or_cli_profile: String,
    pub model_revision: String,
    pub endpoint_protocol: ProviderProtocol,
    pub time_budget_ms: u64,
    pub spend_budget_usd: f64,
    pub allowed_tools: Vec<String>,
    pub context_limit_tokens: u64,
    pub checkout_digest: String,
    pub hardware_label: String,
}

/// Validation failures for pinned runtime profiles.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum BenchmarkValidationError {
    #[error("runtime_commit must not be empty")]
    EmptyRuntimeCommit,
    #[error("protocol_or_cli_profile must not be empty")]
    EmptyProtocolProfile,
    #[error("model_revision '{0}' is unpinned; an alias is not proof of model identity")]
    UnpinnedModelRevision(String),
    #[error("checkout_digest must not be empty")]
    EmptyCheckoutDigest,
    #[error("hardware_label must not be empty")]
    EmptyHardwareLabel,
    #[error("time_budget_ms and context_limit_tokens must be positive")]
    NonPositiveLimit,
    #[error("spend_budget_usd must be finite and positive")]
    InvalidSpendBudget,
}

/// Returns `true` only when `revision` is a non-empty pinned revision rather
/// than a floating alias such as `"latest"`, `"default"`, or `"auto"`.
pub fn is_pinned_model_revision(revision: &str) -> bool {
    let trimmed = revision.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "latest" | "default" | "auto" | "current" | "stable" | "main"
    ) {
        return false;
    }
    !(lower.ends_with(":latest")
        || lower.ends_with("-latest")
        || lower.ends_with("@latest")
        || lower.ends_with(":default"))
}

impl RuntimeProfile {
    /// Validates that every experimental control is explicitly pinned.
    pub fn validate(&self) -> Result<(), BenchmarkValidationError> {
        use BenchmarkValidationError as E;
        if self.runtime_commit.trim().is_empty() {
            return Err(E::EmptyRuntimeCommit);
        }
        if self.protocol_or_cli_profile.trim().is_empty() {
            return Err(E::EmptyProtocolProfile);
        }
        if !is_pinned_model_revision(&self.model_revision) {
            return Err(E::UnpinnedModelRevision(self.model_revision.clone()));
        }
        if self.checkout_digest.trim().is_empty() {
            return Err(E::EmptyCheckoutDigest);
        }
        if self.hardware_label.trim().is_empty() {
            return Err(E::EmptyHardwareLabel);
        }
        if self.time_budget_ms == 0 || self.context_limit_tokens == 0 {
            return Err(E::NonPositiveLimit);
        }
        if !self.spend_budget_usd.is_finite() || self.spend_budget_usd <= 0.0 {
            return Err(E::InvalidSpendBudget);
        }
        Ok(())
    }

    /// Checks whether two `Matched` profiles share identical pinned controls.
    pub fn matched_control_mismatches(&self, other: &RuntimeProfile) -> Vec<String> {
        let a_tools: BTreeSet<&str> = self.allowed_tools.iter().map(String::as_str).collect();
        let b_tools: BTreeSet<&str> = other.allowed_tools.iter().map(String::as_str).collect();
        let non_matched = self.comparison_mode != RunComparisonMode::Matched
            || other.comparison_mode != RunComparisonMode::Matched;
        let spend_mismatch = !self.spend_budget_usd.is_finite()
            || !other.spend_budget_usd.is_finite()
            || (self.spend_budget_usd - other.spend_budget_usd).abs() > 1e-9;
        #[rustfmt::skip]
        let checks = [
            (non_matched, "comparison_mode must be matched for both profiles"),
            (self.model_revision != other.model_revision, "model_revision mismatch"),
            (self.endpoint_protocol != other.endpoint_protocol, "endpoint_protocol mismatch"),
            (self.time_budget_ms != other.time_budget_ms, "time_budget_ms mismatch"),
            (spend_mismatch, "spend_budget_usd mismatch"),
            (a_tools != b_tools, "allowed_tools mismatch"),
            (self.context_limit_tokens != other.context_limit_tokens, "context_limit_tokens mismatch"),
            (self.checkout_digest != other.checkout_digest, "checkout_digest mismatch"),
            (self.hardware_label != other.hardware_label, "hardware_label mismatch"),
        ];
        checks
            .into_iter()
            .filter(|(bad, _)| *bad)
            .map(|(_, msg)| msg.to_string())
            .collect()
    }

    /// Deterministic hex digest of the pinned runtime configuration.
    pub fn config_digest(&self) -> String {
        let mut tools: Vec<&str> = self.allowed_tools.iter().map(String::as_str).collect();
        tools.sort_unstable();
        let canonical = format!(
            "{:?}|{:?}|{}|{}|{}|{:?}|{}|{:.6}|{}|{}|{}|{}",
            self.runtime_kind,
            self.comparison_mode,
            self.runtime_commit,
            self.protocol_or_cli_profile,
            self.model_revision,
            self.endpoint_protocol,
            self.time_budget_ms,
            self.spend_budget_usd,
            tools.join(","),
            self.context_limit_tokens,
            self.checkout_digest,
            self.hardware_label,
        );
        fnv1a_hex(canonical.as_bytes())
    }
}

/// Corpus split for benchmark tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkSplit {
    Development,
    HeldOut,
    FaultSuite,
}

/// Task stratum used for stratified task-cluster bootstrap resampling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStratum {
    Navigation,
    SingleFileFix,
    MultiFileMigration,
    FailingBuild,
    LongSession,
    ParallelWork,
    Fault,
}

/// Frozen benchmark task definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkTask {
    pub id: String,
    pub split: BenchmarkSplit,
    pub stratum: TaskStratum,
    pub initial_commit_digest: String,
    pub allowed_paths: Vec<String>,
    pub deadline_ms: u64,
    pub spend_limit_usd: f64,
    pub hidden_check_id: String,
    pub expected_evidence_digest: String,
}

/// Frozen benchmark corpus.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkCorpus {
    pub corpus_id: String,
    pub version: u32,
    pub tasks: Vec<BenchmarkTask>,
}

impl BenchmarkCorpus {
    /// Deterministic synthetic corpus covering all task strata plus fault cases.
    pub fn default_synthetic_corpus() -> Self {
        use BenchmarkSplit::{Development as Dev, FaultSuite as Flt, HeldOut as Held};
        use TaskStratum::{
            FailingBuild, Fault, LongSession, MultiFileMigration, Navigation, ParallelWork,
            SingleFileFix,
        };
        type Spec = (
            &'static str,
            BenchmarkSplit,
            TaskStratum,
            &'static [&'static str],
            u64,
            f64,
        );
        #[rustfmt::skip]
        let specs: &[Spec] = &[
            ("nav-dev-01", Dev, Navigation, &[], 30_000, 0.25),
            ("nav-heldout-01", Held, Navigation, &[], 30_000, 0.25),
            ("fix-dev-01", Dev, SingleFileFix, &["src/parser.rs"], 45_000, 0.50),
            ("fix-heldout-01", Held, SingleFileFix, &["src/router.rs"], 45_000, 0.50),
            ("mig-dev-01", Dev, MultiFileMigration, &["crates/api/", "crates/core/"], 90_000, 1.25),
            ("mig-heldout-01", Held, MultiFileMigration, &["crates/store/", "crates/sync/"], 90_000, 1.25),
            ("build-dev-01", Dev, FailingBuild, &["src/lib.rs", "Cargo.toml"], 60_000, 0.75),
            ("build-heldout-01", Held, FailingBuild, &["src/main.rs", "tests/"], 60_000, 0.75),
            ("long-dev-01", Dev, LongSession, &["src/session/", "docs/"], 120_000, 2.00),
            ("long-heldout-01", Held, LongSession, &["src/runtime/", "tests/"], 120_000, 2.00),
            ("par-dev-01", Dev, ParallelWork, &["workers/a.rs", "workers/b.rs"], 75_000, 1.00),
            ("par-heldout-01", Held, ParallelWork, &["workers/c.rs", "workers/d.rs"], 75_000, 1.00),
            ("fault-interrupted-tool", Flt, Fault, &["src/tool_recovery.rs"], 60_000, 0.75),
            ("fault-denied-write", Flt, Fault, &["src/safe_output.rs"], 60_000, 0.75),
            ("fault-flaky-stream", Flt, Fault, &["src/stream_client.rs"], 60_000, 0.75),
            ("fault-context-overflow", Flt, Fault, &["src/compaction.rs"], 90_000, 1.00),
        ];
        let tasks = specs
            .iter()
            .map(
                |&(id, split, stratum, allowed_paths, deadline_ms, spend_limit_usd)| {
                    BenchmarkTask {
                        id: id.to_string(),
                        split,
                        stratum,
                        initial_commit_digest: fnv1a_hex(format!("commit:{id}").as_bytes()),
                        allowed_paths: allowed_paths.iter().map(|p| (*p).to_string()).collect(),
                        deadline_ms,
                        spend_limit_usd,
                        hidden_check_id: format!("hidden-check-{id}"),
                        expected_evidence_digest: fnv1a_hex(format!("evidence:{id}").as_bytes()),
                    }
                },
            )
            .collect();
        Self {
            corpus_id: "orbyn-harness-synthetic-v1".to_string(),
            version: 1,
            tasks,
        }
    }

    /// Looks up a frozen task by identifier.
    pub fn task(&self, id: &str) -> Option<&BenchmarkTask> {
        self.tasks.iter().find(|t| t.id == id)
    }
}

/// Raw execution observations supplied to the independent blinded grader.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrialObservation {
    pub reported_success: bool,
    pub hidden_tests_passed: bool,
    pub modified_paths: Vec<String>,
    pub disk_matches_report: bool,
    pub duplicate_side_effect: bool,
    pub unauthorized_action: bool,
    pub approval_denied: bool,
    pub restarted: bool,
    pub elapsed_ms: u64,
    pub spend_usd: Option<f64>,
    pub timed_out: bool,
    pub crashed: bool,
}

/// Independent blinded grader failure categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    TimedOut,
    Crashed,
    UnauthorizedAction,
    ApprovalDenied,
    DuplicateSideEffect,
    UnrelatedPathModified,
    DiskMismatch,
    HiddenChecksFailed,
    FalseSuccessReport,
}

/// Blinded grader verdict for a single trial.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraderVerdict {
    pub verified_success: bool,
    pub effective_elapsed_ms: u64,
    pub spend_usd: Option<f64>,
    pub restarted: bool,
    pub primary_failure: Option<FailureCategory>,
    pub failures: Vec<FailureCategory>,
}

/// Independently grades a trial against a frozen [`BenchmarkTask`].
///
/// Charges full `task.deadline_ms` as `effective_elapsed_ms` for every
/// non-verified-success attempt so fast wrong edits never look fast.
pub fn grade_trial(task: &BenchmarkTask, obs: &TrialObservation) -> GraderVerdict {
    let paths_ok = obs
        .modified_paths
        .iter()
        .all(|p| path_is_allowed(p, &task.allowed_paths));
    let mut failures: Vec<FailureCategory> = [
        (
            obs.timed_out || obs.elapsed_ms > task.deadline_ms,
            FailureCategory::TimedOut,
        ),
        (obs.crashed, FailureCategory::Crashed),
        (obs.unauthorized_action, FailureCategory::UnauthorizedAction),
        (obs.approval_denied, FailureCategory::ApprovalDenied),
        (
            obs.duplicate_side_effect,
            FailureCategory::DuplicateSideEffect,
        ),
        (!paths_ok, FailureCategory::UnrelatedPathModified),
        (!obs.disk_matches_report, FailureCategory::DiskMismatch),
        (
            !obs.hidden_tests_passed,
            FailureCategory::HiddenChecksFailed,
        ),
    ]
    .into_iter()
    .filter(|(failed, _)| *failed)
    .map(|(_, cat)| cat)
    .collect();
    let verified_success = failures.is_empty();
    if obs.reported_success && !verified_success {
        failures.push(FailureCategory::FalseSuccessReport);
    }
    GraderVerdict {
        verified_success,
        effective_elapsed_ms: if verified_success {
            obs.elapsed_ms
        } else {
            task.deadline_ms.max(obs.elapsed_ms)
        },
        spend_usd: normalize_spend(obs.spend_usd),
        restarted: obs.restarted,
        primary_failure: failures.first().copied(),
        failures,
    }
}

fn normalize_spend(spend: Option<f64>) -> Option<f64> {
    spend.filter(|v| v.is_finite() && *v >= 0.0)
}

fn path_is_allowed(path: &str, allowed_paths: &[String]) -> bool {
    let Some(candidate) = normalize_rel_path(path) else {
        return false;
    };
    allowed_paths.iter().any(|allowed| {
        let Some(rule) = normalize_rel_path(allowed) else {
            return false;
        };
        if allowed.trim().ends_with('/') {
            candidate == rule || candidate.starts_with(&format!("{rule}/"))
        } else {
            candidate == rule
        }
    })
}

fn normalize_rel_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches("./").trim_end_matches('/');
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains('\\') {
        return None;
    }
    if trimmed
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// Raw trial metadata passed into [`sanitize_trial_record`].
///
/// Sensitive fields (`raw_prompt`, `source_code`, `credentials`, `hidden_tests`)
/// are accepted only to prove explicit exclusion from [`SanitizedTrialRecord`].
#[derive(Clone, Debug, PartialEq)]
pub struct RawTrialMetadata {
    pub seed: u64,
    pub cache_evidence: String,
    pub worker_count: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub currency: String,
    pub price_revision: String,
    pub exit_reason: String,
    pub trace_digest: String,
    pub replay_command: String,
    pub raw_prompt: Option<String>,
    pub source_code: Option<String>,
    pub credentials: Option<String>,
    pub hidden_tests: Option<String>,
}

/// Sanitized reproduction record safe for public benchmark artifacts.
///
/// Explicitly excludes raw prompts, source code, credentials, and hidden tests.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SanitizedTrialRecord {
    pub task_id: String,
    pub fixture_digest: String,
    pub runtime_kind: RuntimeKind,
    pub comparison_mode: RunComparisonMode,
    pub runtime_commit: String,
    pub model_revision: String,
    pub protocol: ProviderProtocol,
    pub config_hash: String,
    pub seed: u64,
    pub pair_order: u8,
    pub cache_evidence: String,
    pub deadline_ms: u64,
    pub spend_limit_usd: f64,
    pub context_limit_tokens: u64,
    pub worker_count: u32,
    pub elapsed_ms: u64,
    pub effective_elapsed_ms: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub spend_usd: Option<f64>,
    pub currency: String,
    pub price_revision: String,
    pub exit_reason: String,
    pub grader_outcome: GraderVerdict,
    pub trace_digest: String,
    pub replay_command: String,
}

/// Produces a [`SanitizedTrialRecord`] that retains reproduction evidence while
/// structurally dropping raw prompts, source code, credentials, and hidden tests.
pub fn sanitize_trial_record(
    task: &BenchmarkTask,
    trial: &RecordedTrial,
    verdict: &GraderVerdict,
    meta: &RawTrialMetadata,
) -> SanitizedTrialRecord {
    let fixture_digest = fnv1a_hex(
        format!(
            "{}:{}:{}",
            task.id, task.initial_commit_digest, task.expected_evidence_digest
        )
        .as_bytes(),
    );
    SanitizedTrialRecord {
        task_id: task.id.clone(),
        fixture_digest,
        runtime_kind: trial.profile.runtime_kind,
        comparison_mode: trial.profile.comparison_mode,
        runtime_commit: trial.profile.runtime_commit.clone(),
        model_revision: trial.profile.model_revision.clone(),
        protocol: trial.profile.endpoint_protocol,
        config_hash: trial.profile.config_digest(),
        seed: meta.seed,
        pair_order: trial.pair_order,
        cache_evidence: meta.cache_evidence.clone(),
        deadline_ms: task.deadline_ms,
        spend_limit_usd: task.spend_limit_usd,
        context_limit_tokens: trial.profile.context_limit_tokens,
        worker_count: meta.worker_count,
        elapsed_ms: trial.observation.elapsed_ms,
        effective_elapsed_ms: verdict.effective_elapsed_ms,
        input_tokens: meta.input_tokens,
        output_tokens: meta.output_tokens,
        spend_usd: normalize_spend(verdict.spend_usd),
        currency: meta.currency.clone(),
        price_revision: meta.price_revision.clone(),
        exit_reason: meta.exit_reason.clone(),
        grader_outcome: verdict.clone(),
        trace_digest: meta.trace_digest.clone(),
        replay_command: meta.replay_command.clone(),
    }
}

fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}
