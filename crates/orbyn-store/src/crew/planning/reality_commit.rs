//! Re-read evidence in the same transaction that publishes the candidate verdicts.
use orbyn_contracts::{ComparisonState, CrewRealityRun, RealityRunStatus, ScenarioStatus};
use rusqlite::Transaction;

use super::super::crew_counterexample_comparisons::{
    comparison_record, counterexample_comparison_digest,
};
use super::super::crew_counterexamples::latest_scenario;
use super::{RealityBindingState, binding_record, reality_measurement_digest, receipt_record};
use crate::error::{CoreError, Result};
use crate::util::{parse_time, unix_now};

fn stale() -> CoreError {
    CoreError::Stale("Reality evidence is no longer current.".into())
}

pub(super) fn ensure_live_run(tx: &Transaction<'_>, project: &str, id: &str) -> Result<()> {
    let run = crate::crew_reality::load_run(tx, project, id)?;
    let start = parse_time(&run.created_at).ok_or_else(stale)?;
    if run.status != RealityRunStatus::Proposed
        || unix_now() >= start.saturating_add(i64::from(run.time_budget_secs))
    {
        return Err(stale());
    }
    Ok(())
}

pub(crate) fn validate_import(
    tx: &Transaction<'_>,
    run: &CrewRealityRun,
    comparison: &str,
    digest: &str,
) -> Result<()> {
    let project = &run.project_id;
    let binding = binding_record(tx, project, comparison)?;
    let identity = &binding.identity;
    let evidence = binding.evidence.as_ref().ok_or_else(stale)?;
    if binding.state != RealityBindingState::Ready
        || identity.reality_run_id != run.id
        || identity.initiated_by != run.created_by
        || identity.base_revision != run.base_revision
        || identity.fixture_digest != run.fixture_digest
    {
        return Err(stale());
    }
    let record = comparison_record(tx, project, comparison)?;
    let scenario = latest_scenario(tx, project, &identity.scenario_id)?;
    if record.digest != identity.comparison_digest
        || counterexample_comparison_digest(&record)? != record.digest
        || record.error.is_some()
        || matches!(
            record.state,
            ComparisonState::Running | ComparisonState::Inconclusive
        )
        || scenario.status != ScenarioStatus::Active
        || scenario.version != identity.scenario_version
        || scenario.digest != identity.scenario_digest
    {
        return Err(stale());
    }
    let receipts = receipt_record(tx, project, comparison)?;
    let expected = &evidence.gate_receipt_digests;
    if expected.len() != identity.mapping.len()
        || receipts.len() != expected.len()
        || identity.mapping.iter().zip(expected).any(|(entry, hash)| {
            !receipts.iter().any(|receipt| {
                receipt.candidate_id == entry.reality_candidate_id && receipt.digest == *hash
            })
        })
        || reality_measurement_digest(&binding, &record.digest, expected)? != digest
    {
        return Err(stale());
    }
    Ok(())
}
