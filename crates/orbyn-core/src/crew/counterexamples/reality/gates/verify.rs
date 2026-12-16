use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use orbyn_contracts::RealityEvaluationCriteria;
use orbyn_store::{GateReceipt, gate_receipt_digest};

use super::{GATE_VERIFIER, GateCommand, GateProfile, parse_metrics, passed, run_command};
use crate::app::Core;
use crate::crew::reality::measured::IndependentGates;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

use super::{Placeholders, verify_workspace_unchanged, workspace_state};

/// Runs the configured independent gates for every mapped candidate and stores one receipt per
/// candidate. A command failure is recorded as false evidence; a missing receipt blocks import.
pub async fn verify_gates(
    core: &Core,
    project: &str,
    comparison: &str,
    profile: &GateProfile,
) -> Result<Vec<GateReceipt>> {
    core.counterexample_access(project)?;
    profile.validate()?;
    // One independent verification pass per comparison at a time; a concurrent caller waits and
    // then observes either the stored receipts or a clean failure, never a half-written batch.
    let _guard = core.crew.counterexamples.lock_gate_verify().await;
    let binding = core
        .store
        .counterexample_reality_binding(project, comparison)?;
    let run = core
        .store
        .get_reality_run(project, &binding.identity.reality_run_id)?;
    if run.status != orbyn_contracts::RealityRunStatus::Proposed {
        return Err(CoreError::Stale(
            "The Reality run is no longer proposed; gates cannot be attached.".into(),
        ));
    }
    // Refuse a profile that cannot satisfy the run's declared required criteria before running
    // anything, so a missing optional gate does not leave a bound comparison half-verified.
    let criteria = &run.criteria;
    if criteria.require_offline_compatible && profile.offline.is_none() {
        return Err(CoreError::Invalid(
            "The Reality criteria require an offline gate command in the profile.".into(),
        ));
    }
    if criteria.require_accessibility_passed && profile.accessibility.is_none() {
        return Err(CoreError::Invalid(
            "The Reality criteria require an accessibility gate command in the profile.".into(),
        ));
    }
    if (criteria.max_latency_p95_ms.is_some()
        || criteria.max_memory_peak_mb.is_some()
        || criteria.primary_metric.is_some())
        && profile.metrics.is_none()
    {
        return Err(CoreError::Invalid(
            "The Reality criteria require measured numeric metrics; configure a metrics gate command.".into(),
        ));
    }
    let existing = core
        .store
        .counterexample_gate_receipts(project, comparison)?;
    if !existing.is_empty() {
        if binding.state == orbyn_store::RealityBindingState::Ready
            && existing.len() == binding.identity.mapping.len()
            && existing
                .iter()
                .all(|receipt| receipt.profile_digest == profile.digest())
        {
            return Ok(existing);
        }
        return Err(CoreError::Stale(
            "Gate evidence already exists for this comparison; bind a fresh comparison to verify again.".into(),
        ));
    }
    let profile_digest = profile.digest();
    let temp_root = core
        .config
        .data_dir
        .join("counterexamples-gates")
        .join(new_id());
    std::fs::create_dir_all(&temp_root)?;
    let mut receipts = Vec::with_capacity(binding.identity.mapping.len());
    let outcome = async {
        for entry in &binding.identity.mapping {
            let workspace = Path::new(&entry.workspace);
            let before = workspace_state(workspace).await?;
            verify_workspace_unchanged(&before, entry)?;
            let values = Placeholders {
                base: &binding.identity.base_revision,
                commit: &entry.commit,
                tree: &entry.tree,
                workspace: &entry.workspace,
                candidate_id: &entry.reality_candidate_id,
                comparison_id: comparison,
                reality_run_id: &binding.identity.reality_run_id,
            };
            let mut commands = Vec::new();
            for (gate, command) in [
                ("tests", &profile.tests),
                ("migration", &profile.migration),
                ("security", &profile.security),
            ] {
                let (receipt, _) =
                    run_command(workspace, &temp_root, command, gate, &values).await?;
                commands.push(receipt);
                let after = workspace_state(workspace).await?;
                verify_workspace_unchanged(&after, entry)?;
            }
            let mut offline = None;
            if let Some(command) = &profile.offline {
                let (receipt, _) =
                    run_command(workspace, &temp_root, command, "offline", &values).await?;
                offline = Some(passed(&receipt));
                commands.push(receipt);
                verify_workspace_unchanged(&workspace_state(workspace).await?, entry)?;
            }
            let mut accessibility = None;
            if let Some(command) = &profile.accessibility {
                let (receipt, _) =
                    run_command(workspace, &temp_root, command, "accessibility", &values).await?;
                accessibility = Some(passed(&receipt));
                commands.push(receipt);
                verify_workspace_unchanged(&workspace_state(workspace).await?, entry)?;
            }
            let (mut latency_p95_ms, mut memory_peak_mb) = (None, None);
            let mut metrics = BTreeMap::new();
            if let Some(command) = &profile.metrics {
                let as_gate = GateCommand {
                    program: command.program.clone(),
                    args: command.args.clone(),
                    cwd: command.cwd.clone(),
                    timeout_secs: command.timeout_secs,
                };
                let (receipt, stdout) =
                    run_command(workspace, &temp_root, &as_gate, "metrics", &values).await?;
                if passed(&receipt)
                    && let Some(parsed) = parse_metrics(&stdout)
                {
                    latency_p95_ms = parsed.latency_p95_ms;
                    memory_peak_mb = parsed.memory_peak_mb;
                    metrics = parsed.metrics;
                }
                commands.push(receipt);
                verify_workspace_unchanged(&workspace_state(workspace).await?, entry)?;
            }
            let command_for = |gate: &str| commands.iter().find(|receipt| receipt.gate == gate);
            let tests = command_for("tests").is_some_and(passed);
            let migration = command_for("migration").is_some_and(passed);
            let security = command_for("security").is_some_and(passed);
            let mut receipt = GateReceipt {
                project_id: project.to_owned(),
                comparison_id: comparison.to_owned(),
                reality_run_id: binding.identity.reality_run_id.clone(),
                candidate_id: entry.reality_candidate_id.clone(),
                comparison_candidate_id: entry.comparison_candidate_id.clone(),
                commit: entry.commit.clone(),
                tree: entry.tree.clone(),
                workspace: entry.workspace.clone(),
                verifier: GATE_VERIFIER.to_owned(),
                profile_digest: profile_digest.clone(),
                tests,
                migration,
                security,
                offline,
                accessibility,
                latency_p95_ms,
                memory_peak_mb,
                metrics,
                commands,
                digest: String::new(),
                created_at: now(),
            };
            receipt.digest = gate_receipt_digest(&receipt);
            receipts.push(receipt);
        }
        Ok::<(), CoreError>(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&temp_root);
    outcome?;
    // One transaction for the whole batch: a failure or interruption stores no partial evidence.
    core.store.counterexample_record_gate_receipts(&receipts)?;
    Ok(receipts)
}

/// True when the receipt's booleans match its recorded commands and the mandatory commands exist.
pub fn receipt_is_consistent(receipt: &GateReceipt) -> bool {
    if receipt.verifier != GATE_VERIFIER || receipt.profile_digest.len() != 64 {
        return false;
    }
    let mut seen = HashSet::new();
    for command in &receipt.commands {
        if !seen.insert(command.gate.as_str())
            || !matches!(
                command.gate.as_str(),
                "tests" | "migration" | "security" | "offline" | "accessibility" | "metrics"
            )
        {
            return false;
        }
    }
    let command = |gate: &str| receipt.commands.iter().find(|entry| entry.gate == gate);
    if command("tests").is_none() || command("migration").is_none() || command("security").is_none()
    {
        return false;
    }
    receipt.tests == command("tests").is_some_and(passed)
        && receipt.migration == command("migration").is_some_and(passed)
        && receipt.security == command("security").is_some_and(passed)
        && receipt.offline == command("offline").map(passed)
        && receipt.accessibility == command("accessibility").map(passed)
        && (receipt.latency_p95_ms.is_none() && receipt.memory_peak_mb.is_none()
            || command("metrics").is_some())
}

/// Creates the `IndependentGates` payload from a receipt and checks the run's required criteria.
pub fn gates_for(
    receipt: &GateReceipt,
    criteria: &RealityEvaluationCriteria,
) -> Result<IndependentGates> {
    if !receipt_is_consistent(receipt) {
        return Err(CoreError::Stale(
            "The independent gate receipt is incomplete or inconsistent.".into(),
        ));
    }
    if criteria.require_offline_compatible && receipt.offline.is_none() {
        return Err(CoreError::Stale(
            "The Reality criteria require an offline receipt that was not verified.".into(),
        ));
    }
    if criteria.require_accessibility_passed && receipt.accessibility.is_none() {
        return Err(CoreError::Stale(
            "The Reality criteria require an accessibility receipt that was not verified.".into(),
        ));
    }
    if criteria.max_latency_p95_ms.is_some() && receipt.latency_p95_ms.is_none() {
        return Err(CoreError::Stale(
            "The Reality criteria require a measured p95 latency that was not verified.".into(),
        ));
    }
    if criteria.max_memory_peak_mb.is_some() && receipt.memory_peak_mb.is_none() {
        return Err(CoreError::Stale(
            "The Reality criteria require a measured peak memory that was not verified.".into(),
        ));
    }
    if let Some(primary) = criteria.primary_metric.as_deref() {
        let measured = match primary {
            "latency_p95_ms" => receipt.latency_p95_ms.is_some(),
            "memory_peak_mb" => receipt.memory_peak_mb.is_some(),
            key => receipt.metrics.contains_key(key),
        };
        if !measured {
            return Err(CoreError::Stale(format!(
                "The Reality criteria require primary metric '{primary}', which was not measured."
            )));
        }
    }
    Ok(IndependentGates {
        commit: receipt.commit.clone(),
        tree: receipt.tree.clone(),
        digest: receipt.digest.clone(),
        tests: receipt.tests,
        migration: receipt.migration,
        security: receipt.security,
        offline: receipt.offline,
        accessibility: receipt.accessibility,
        latency_p95_ms: receipt.latency_p95_ms,
        memory_peak_mb: receipt.memory_peak_mb,
        metrics: receipt.metrics.clone(),
    })
}
