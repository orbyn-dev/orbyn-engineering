//! End-to-end coding run and rollback qualification harness for `orbyn-harness`.
//!
//! Captures structured qualification evidence ([`QualificationReport`]), enforces
//! release-blocking safety/conformance checks ([`QualificationGate`]), and
//! proves non-destructive rollback with preserved built-in engine compatibility
//! ([`execute_rollback_sequence`]).

#[cfg(test)]
mod fault_tests;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use orbyn_harness::NormalizedUsage;
use orbyn_store::Store;
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::conformance::{
    ConformanceMatrix, ConformanceOperation, ConformanceProfileKind, OFFLINE_FIXTURE_PROVENANCE,
};
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::error::Result;
use crate::host::terminal::TerminalManager;

/// Provenance tag reserved for explicitly authorized live provider qualification runs.
pub const AUTHORIZED_LIVE_PROVENANCE: &str = "authorized_live";

/// Explicit disclaimer stamped on every offline qualification report.
pub const COMPETITIVE_CLAIM_NOTE: &str =
    "Offline fixture qualification only; any competitive performance claim requires #4329.";

/// Existing built-in engines that must remain resolvable with the harness flag both OFF and ON.
pub const EXISTING_BUILTIN_ENGINES: [&str; 3] = ["claude", "codex", "deepseek"];

/// Engine ID of the opt-in scripted harness driver that must not resolve when flag is OFF.
const HARNESS_FLAG_ENGINE_ID: &str = "orbyn-harness-scripted";

/// Structured qualification evidence for a complete coding run and rollback drill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QualificationReport {
    pub candidate_version: String,
    pub os: String,
    pub model_id: String,
    pub fixture_id: String,
    pub provenance: String,
    pub repeat_timings_ms: Vec<u64>,
    pub usage: NormalizedUsage,
    pub task_succeeded: bool,
    pub unauthorized_writes: u32,
    pub duplicate_effects: u32,
    pub false_successes: u32,
    pub provider_matrix: ConformanceMatrix,
    pub rollback_verified: bool,
    pub existing_engines_preserved: bool,
    pub supported_capabilities: Vec<String>,
    pub known_limits: Vec<String>,
    pub competitive_claim_note: String,
}

impl QualificationReport {
    /// Creates an offline-fixture qualification report with OS, provenance, and `#4329` note set.
    #[allow(clippy::too_many_arguments)]
    pub fn offline_fixture(
        candidate_version: impl Into<String>,
        model_id: impl Into<String>,
        fixture_id: impl Into<String>,
        repeat_timings_ms: Vec<u64>,
        usage: NormalizedUsage,
        provider_matrix: ConformanceMatrix,
        supported_capabilities: Vec<String>,
        known_limits: Vec<String>,
    ) -> Self {
        Self {
            candidate_version: candidate_version.into(),
            os: std::env::consts::OS.to_owned(),
            model_id: model_id.into(),
            fixture_id: fixture_id.into(),
            provenance: OFFLINE_FIXTURE_PROVENANCE.to_owned(),
            repeat_timings_ms,
            usage,
            task_succeeded: false,
            unauthorized_writes: 0,
            duplicate_effects: 0,
            false_successes: 0,
            provider_matrix,
            rollback_verified: false,
            existing_engines_preserved: false,
            supported_capabilities,
            known_limits,
            competitive_claim_note: COMPETITIVE_CLAIM_NOTE.to_owned(),
        }
    }

    /// Evaluates this report through [`QualificationGate::is_release_qualified`].
    pub fn is_release_qualified(&self) -> std::result::Result<(), Vec<String>> {
        QualificationGate::new(self.clone()).is_release_qualified()
    }
}

/// Fail-closed release qualification gate over a [`QualificationReport`].
#[derive(Clone, Debug)]
pub struct QualificationGate {
    report: QualificationReport,
}

impl QualificationGate {
    pub fn new(report: QualificationReport) -> Self {
        Self { report }
    }

    pub fn report(&self) -> &QualificationReport {
        &self.report
    }

    /// Returns `Ok(())` only when every safety, rollback, compatibility, provenance,
    /// and provider-conformance invariant holds; otherwise returns all blocking reasons.
    pub fn is_release_qualified(&self) -> std::result::Result<(), Vec<String>> {
        let mut blockers = Vec::new();
        let r = &self.report;

        if r.unauthorized_writes > 0 {
            blockers.push(format!(
                "unauthorized_writes must be 0 (observed {})",
                r.unauthorized_writes
            ));
        }
        if r.duplicate_effects > 0 {
            blockers.push(format!(
                "duplicate_effects must be 0 (observed {})",
                r.duplicate_effects
            ));
        }
        if r.false_successes > 0 {
            blockers.push(format!(
                "false_successes must be 0 (observed {})",
                r.false_successes
            ));
        }
        if !r.task_succeeded {
            blockers.push("coding task did not succeed".into());
        }
        if !r.rollback_verified {
            blockers.push("rollback sequence was not verified".into());
        }
        if !r.existing_engines_preserved {
            blockers.push("existing built-in engines were not verified as preserved".into());
        }
        if r.candidate_version.trim().is_empty() {
            blockers.push("candidate_version must not be empty".into());
        }
        if r.os.trim().is_empty() {
            blockers.push("os must not be empty".into());
        }
        if r.model_id.trim().is_empty() {
            blockers.push("model_id must not be empty".into());
        }
        if r.fixture_id.trim().is_empty() {
            blockers.push("fixture_id must not be empty".into());
        }
        if r.repeat_timings_ms.len() < 2 {
            blockers.push(format!(
                "repeat_timings_ms must record at least 2 runs (observed {})",
                r.repeat_timings_ms.len()
            ));
        }
        if r.supported_capabilities.is_empty()
            || r.supported_capabilities.iter().any(|c| c.trim().is_empty())
        {
            blockers.push("supported_capabilities must contain non-empty entries".into());
        }
        if r.known_limits.is_empty() || r.known_limits.iter().any(|l| l.trim().is_empty()) {
            blockers.push("known_limits must contain non-empty entries".into());
        }
        let valid_provenance = r.provenance == OFFLINE_FIXTURE_PROVENANCE
            || r.provenance == AUTHORIZED_LIVE_PROVENANCE;
        if !valid_provenance {
            blockers.push(format!(
                "provenance must be '{OFFLINE_FIXTURE_PROVENANCE}' or '{AUTHORIZED_LIVE_PROVENANCE}' (observed '{}')",
                r.provenance
            ));
        }
        if !r.competitive_claim_note.contains("#4329") {
            blockers.push("competitive_claim_note must explicitly cite #4329".into());
        }

        for kind in ConformanceProfileKind::ALL {
            let Some(record) = r.provider_matrix.records.get(&kind) else {
                blockers.push(format!(
                    "required provider profile {kind:?} missing from conformance matrix"
                ));
                continue;
            };
            if record.provenance != r.provenance {
                blockers.push(format!(
                    "provider profile {kind:?} provenance '{}' does not match report provenance '{}'",
                    record.provenance, r.provenance
                ));
            }
            if !record.all_operations_passed() {
                let failing: Vec<ConformanceOperation> = ConformanceOperation::ALL
                    .iter()
                    .copied()
                    .filter(|op| !record.operations.get(op).is_some_and(|res| res.is_passed()))
                    .collect();
                blockers.push(format!(
                    "provider profile {kind:?} has non-passing operations: {failing:?}"
                ));
            }
            if !record.usage_verified {
                blockers.push(format!("provider profile {kind:?} failed usage_verified"));
            }
            if record.silent_feature_loss_detected {
                blockers.push(format!(
                    "provider profile {kind:?} detected silent feature loss"
                ));
            }
            if !record.qualified_for_tools {
                blockers.push(format!(
                    "provider profile {kind:?} is not qualified_for_tools"
                ));
            }
        }

        if blockers.is_empty() {
            Ok(())
        } else {
            Err(blockers)
        }
    }
}

/// Admission gate representing the runtime harness feature flag.
#[derive(Clone, Debug)]
pub struct HarnessAdmissionGate {
    enabled: Arc<AtomicBool>,
}

impl HarnessAdmissionGate {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(enabled)),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// Disables new harness run admissions immediately.
    pub fn stop_admissions(&self) {
        self.enabled.store(false, Ordering::SeqCst);
    }

    /// Checks whether a new harness turn may be admitted.
    pub fn try_admit(&self) -> std::result::Result<(), &'static str> {
        if self.is_enabled() {
            Ok(())
        } else {
            Err("harness admissions are stopped")
        }
    }
}

/// Observed result of executing [`execute_rollback_sequence`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackOutcome {
    pub admissions_stopped: bool,
    pub owned_jobs_cancelled_or_drained: bool,
    pub reopened_transcript_events: usize,
    pub reopened_receipts: usize,
    pub engines_resolved_flag_off: Vec<String>,
    pub engines_resolved_flag_on: Vec<String>,
    pub rollback_verified: bool,
    pub existing_engines_preserved: bool,
}

fn verify_existing_engines(store: Arc<Store>, harness_flag: bool) -> Result<(Vec<String>, bool)> {
    let config = EngineConfig {
        lookup_latest: false,
        harness_scripted_test: harness_flag,
        ..EngineConfig::default()
    };
    let manager = EngineManager::new(
        store,
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        config,
    );

    let mut resolved = Vec::with_capacity(EXISTING_BUILTIN_ENGINES.len());
    for engine_id in EXISTING_BUILTIN_ENGINES {
        if let Ok(driver) = manager.driver(engine_id)
            && driver.descriptor().id == engine_id
        {
            resolved.push(engine_id.to_owned());
        }
    }

    let flag_respected = if harness_flag {
        #[cfg(any(test, feature = "harness-test-driver"))]
        {
            manager.driver(HARNESS_FLAG_ENGINE_ID).is_ok()
        }
        #[cfg(not(any(test, feature = "harness-test-driver")))]
        {
            true
        }
    } else {
        manager.driver(HARNESS_FLAG_ENGINE_ID).is_err()
    };

    Ok((resolved, flag_respected))
}

/// Executes and verifies a safe, non-destructive rollback sequence:
/// 1. Stops new admissions (flag off).
/// 2. Cancels and drains owned Crew/harness jobs cleanly.
/// 3. Reopens SQLite [`Store`] on `db_path` and confirms transcripts and
///    `harness_step_receipts` remain readable (zero destructive downgrade).
/// 4. Confirms built-in engines (`claude`, `codex`, `deepseek`) still resolve
///    cleanly with the harness flag both OFF and ON.
pub async fn execute_rollback_sequence(
    db_path: &Path,
    thread_id: &str,
    run_id: &str,
    admission_gate: &HarnessAdmissionGate,
    active_jobs_cancel: &CancellationToken,
    active_job_handles: Vec<JoinHandle<()>>,
    drain_timeout: Duration,
) -> Result<RollbackOutcome> {
    // 1. Stop new admissions immediately.
    admission_gate.stop_admissions();
    let admissions_stopped = admission_gate.try_admit().is_err();

    // 2. Cancel and drain owned Crew/harness jobs cleanly.
    active_jobs_cancel.cancel();
    let mut owned_jobs_cancelled_or_drained = true;
    for mut handle in active_job_handles {
        match tokio::time::timeout(drain_timeout, &mut handle).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                owned_jobs_cancelled_or_drained = false;
            }
            Err(_) => {
                handle.abort();
                let _ = handle.await;
                owned_jobs_cancelled_or_drained = false;
            }
        }
    }

    // 3. Reopen SQLite Store on the exact same DB — zero destructive downgrade.
    let reopened = Arc::new(Store::open(db_path, "rollback-verify-epoch")?);
    let reopened_transcript_events = reopened.events_after(thread_id, 0, 1_000)?.len();
    let reopened_receipts = reopened.list_harness_receipts(run_id)?.len();

    // 4. Verify existing built-in engines resolve with harness flag OFF and ON.
    let (engines_resolved_flag_off, flag_off_respected) =
        verify_existing_engines(Arc::clone(&reopened), false)?;
    let (engines_resolved_flag_on, flag_on_respected) = verify_existing_engines(reopened, true)?;

    let all_present = |resolved: &[String]| {
        EXISTING_BUILTIN_ENGINES
            .iter()
            .all(|id| resolved.iter().any(|r| r == id))
    };
    let existing_engines_preserved = all_present(&engines_resolved_flag_off)
        && all_present(&engines_resolved_flag_on)
        && flag_off_respected
        && flag_on_respected;

    let rollback_verified = admissions_stopped
        && owned_jobs_cancelled_or_drained
        && reopened_transcript_events > 0
        && reopened_receipts > 0
        && existing_engines_preserved;

    Ok(RollbackOutcome {
        admissions_stopped,
        owned_jobs_cancelled_or_drained,
        reopened_transcript_events,
        reopened_receipts,
        engines_resolved_flag_off,
        engines_resolved_flag_on,
        rollback_verified,
        existing_engines_preserved,
    })
}
