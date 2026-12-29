//! Counterexamples ↔ Next-Gen Reality trusted evidence (migration 133).
//!
//! One explicit binding ties a settled Counterexamples comparison to a proposed Reality run:
//! the one-to-one candidate map, frozen base/fixture/scenario/runner/schedule, merge commit and
//! order, observed commits/trees, and the four canonical physical workspaces. Independent gate
//! receipts are stored beside it at the exact candidate commit/tree. Raw command output is never
//! stored: receipts keep the configured command, exit code, duration, output SHA-256 and size.
//! Only the in-process trusted producer writes these rows; no HTTP route exposes them.
use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::Store;
use super::crew_counterexamples::{audit, check, parse};
use crate::error::{CoreError, Result};
use crate::util::{now, sha256_hex};

#[path = "reality_commit.rs"]
mod reality_commit;
pub(crate) use reality_commit::validate_import;

pub const REALITY_BINDING_SCHEMA: &str = "orbyn.counterexample.reality-binding.v1";
pub const GATE_RECEIPT_SCHEMA: &str = "orbyn.counterexample.gate-receipt.v1";

#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RealityBindingState {
    Bound,
    Ready,
}

impl RealityBindingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::Ready => "ready",
        }
    }
}

/// One explicit one-to-one candidate binding: comparison role (`a`/`b`), comparison candidate id,
/// Reality candidate id, the frozen branch/commit/tree and the observed physical workspace.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealityCandidateBinding {
    pub role: String,
    pub comparison_candidate_id: String,
    pub reality_candidate_id: String,
    pub label: String,
    pub worktree_branch: String,
    pub declared_worktree_path: Option<String>,
    pub commit: String,
    pub tree: String,
    pub workspace: String,
}

/// The frozen identity of a bound comparison. Its digest is recomputed by the measurement source.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealityBindingIdentity {
    pub project_id: String,
    pub comparison_id: String,
    pub reality_run_id: String,
    pub initiated_by: String,
    pub base_revision: String,
    pub fixture_digest: String,
    pub scenario_id: String,
    pub scenario_version: u32,
    pub scenario_digest: String,
    pub runner_name: String,
    pub runner_version: String,
    pub runner_digest: String,
    pub schedule_id: u32,
    pub schedule_label: String,
    /// Always `a_then_b`; verified by finding a merge commit whose first parent is A and second is B.
    pub merge_order: String,
    pub merge_commit: String,
    pub base_commit: String,
    pub base_tree: String,
    pub base_workspace: String,
    pub combined_commit: String,
    pub combined_tree: String,
    pub combined_workspace: String,
    pub mapping: Vec<RealityCandidateBinding>,
    pub elapsed_ms: u64,
    pub spend_cents: u32,
    pub comparison_digest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealityBindingEvidence {
    /// Gate receipt digests ordered by the binding mapping's Reality candidate id.
    pub gate_receipt_digests: Vec<String>,
    pub evidence_digest: String,
    pub verified_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RealityComparisonBinding {
    pub identity: RealityBindingIdentity,
    pub state: RealityBindingState,
    pub binding_digest: String,
    pub evidence: Option<RealityBindingEvidence>,
    pub created_at: String,
    pub updated_at: String,
}

/// One independent gate command's redacted receipt: no raw stdout/stderr is kept.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateCommandReceipt {
    pub gate: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub output_sha256: String,
    pub output_bytes: u64,
}

/// Independent verifier evidence for one candidate at its exact commit/tree/workspace.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GateReceipt {
    pub project_id: String,
    pub comparison_id: String,
    pub reality_run_id: String,
    pub candidate_id: String,
    pub comparison_candidate_id: String,
    pub commit: String,
    pub tree: String,
    pub workspace: String,
    pub verifier: String,
    pub profile_digest: String,
    pub tests: bool,
    pub migration: bool,
    pub security: bool,
    pub offline: Option<bool>,
    pub accessibility: Option<bool>,
    pub latency_p95_ms: Option<u32>,
    pub memory_peak_mb: Option<u32>,
    pub metrics: BTreeMap<String, f64>,
    pub commands: Vec<GateCommandReceipt>,
    pub digest: String,
    pub created_at: String,
}

fn encode<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

fn digest<T: Serialize>(value: &T) -> Result<String> {
    Ok(sha256_hex(&serde_json::to_vec(value)?))
}

/// SHA-256 over the frozen binding identity. The source recomputes this before import.
pub fn reality_binding_digest(identity: &RealityBindingIdentity) -> Result<String> {
    digest(&(REALITY_BINDING_SCHEMA, identity))
}

/// SHA-256 over the binding digest and the ordered gate receipt digests.
pub fn reality_binding_evidence_digest(
    binding_digest: &str,
    gate_receipt_digests: &[String],
) -> Result<String> {
    digest(&(
        "orbyn.counterexample.reality-evidence.v1",
        binding_digest,
        gate_receipt_digests,
    ))
}

/// SHA-256 over a gate receipt with its digest field empty. Rejects tampered receipts.
pub fn gate_receipt_digest(receipt: &GateReceipt) -> Result<String> {
    let mut copy = receipt.clone();
    copy.digest.clear();
    digest(&(GATE_RECEIPT_SCHEMA, &copy))
}

/// SHA-256 over the closed measurement batch: binding identity + evidence + comparison digest +
/// ordered gate receipt digests. This is the Reality evidence digest (`orbyn://…#digest`).
pub fn reality_measurement_digest(
    binding: &RealityComparisonBinding,
    comparison_digest: &str,
    gate_receipt_digests: &[String],
) -> Result<String> {
    let evidence_digest = binding
        .evidence
        .as_ref()
        .map(|evidence| evidence.evidence_digest.as_str())
        .unwrap_or("");
    digest(&(
        "orbyn.counterexample.reality-measurement.v1",
        &binding.binding_digest,
        evidence_digest,
        comparison_digest,
        gate_receipt_digests,
    ))
}

fn binding_record(
    conn: &Connection,
    project: &str,
    comparison: &str,
) -> Result<RealityComparisonBinding> {
    let (state, digest, record): (String, String, String) = conn
        .query_row(
            "SELECT state, binding_digest, record FROM crew_counterexample_reality_bindings
             WHERE project_id=?1 AND comparison_id=?2",
            params![project, comparison],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound("counterexample reality binding".into()))?;
    let binding: RealityComparisonBinding = parse(record)?;
    if binding.identity.project_id != project
        || binding.identity.comparison_id != comparison
        || binding.state.as_str() != state
        || binding.binding_digest != digest
        || reality_binding_digest(&binding.identity)? != binding.binding_digest
    {
        return Err(CoreError::Stale(
            "The Counterexamples Reality binding is inconsistent.".into(),
        ));
    }
    match (&binding.state, &binding.evidence) {
        (RealityBindingState::Bound, None) => {}
        (RealityBindingState::Ready, Some(evidence)) => {
            let expected = reality_binding_evidence_digest(
                &binding.binding_digest,
                &evidence.gate_receipt_digests,
            )?;
            if evidence.evidence_digest != expected {
                return Err(CoreError::Stale(
                    "The Counterexamples Reality evidence binding is inconsistent.".into(),
                ));
            }
        }
        _ => {
            return Err(CoreError::Stale(
                "The Counterexamples Reality binding state is inconsistent.".into(),
            ));
        }
    }
    Ok(binding)
}

fn receipt_record(conn: &Connection, project: &str, comparison: &str) -> Result<Vec<GateReceipt>> {
    let mut rows = conn.prepare(
        "SELECT digest, record FROM crew_counterexample_gate_receipts
         WHERE project_id=?1 AND comparison_id=?2 ORDER BY candidate_id ASC",
    )?;
    let mut out = Vec::new();
    for row in rows.query_map(params![project, comparison], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (digest, record) = row?;
        let receipt: GateReceipt = parse(record)?;
        if receipt.project_id != project
            || receipt.comparison_id != comparison
            || receipt.digest != digest
            || gate_receipt_digest(&receipt)? != receipt.digest
        {
            return Err(CoreError::Stale(
                "A Counterexamples gate receipt failed its digest check.".into(),
            ));
        }
        out.push(receipt);
    }
    Ok(out)
}

/// Validates and inserts one immutable gate receipt inside the caller's transaction.
fn insert_gate_receipt(tx: &rusqlite::Transaction<'_>, receipt: &GateReceipt) -> Result<()> {
    let digest = gate_receipt_digest(receipt)?;
    if receipt.digest != digest {
        return Err(CoreError::Invalid(
            "The gate receipt digest does not match its content.".into(),
        ));
    }
    let record = encode(receipt)?;
    let project = receipt.project_id.clone();
    let comparison = receipt.comparison_id.clone();
    let candidate = receipt.candidate_id.clone();
    check(tx, &project)?;
    reality_commit::ensure_live_run(tx, &project, &receipt.reality_run_id)?;
    let binding = binding_record(tx, &project, &comparison)?;
    if binding.identity.reality_run_id != receipt.reality_run_id {
        return Err(CoreError::Stale(
            "The gate receipt names another Reality run.".into(),
        ));
    }
    let entry = binding
        .identity
        .mapping
        .iter()
        .find(|entry| entry.reality_candidate_id == candidate)
        .ok_or_else(|| {
            CoreError::Invalid("The receipt names a candidate outside the binding.".into())
        })?;
    if entry.commit != receipt.commit
        || entry.tree != receipt.tree
        || entry.workspace != receipt.workspace
        || entry.comparison_candidate_id != receipt.comparison_candidate_id
    {
        return Err(CoreError::Stale(
            "The gate receipt does not match the bound candidate commit, tree or workspace.".into(),
        ));
    }
    let existing: Option<(String, String)> = tx
        .query_row(
            "SELECT digest, record FROM crew_counterexample_gate_receipts
             WHERE project_id=?1 AND comparison_id=?2 AND candidate_id=?3",
            params![project, comparison, candidate],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((old_digest, old_record)) = existing {
        if old_digest == digest && old_record == record {
            return Ok(());
        }
        return Err(CoreError::Stale(
            "A different gate receipt already exists for this candidate; bind a fresh comparison to re-verify.".into(),
        ));
    }
    tx.execute(
        "INSERT INTO crew_counterexample_gate_receipts
         (project_id, comparison_id, candidate_id, digest, record, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            project,
            comparison,
            candidate,
            digest,
            record,
            receipt.created_at
        ],
    )?;
    audit(tx, &project, "reality.gates", &comparison)
}

impl Store {
    /// Reads and authenticates one binding (identity digest, state and evidence digest).
    pub fn counterexample_reality_binding(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<RealityComparisonBinding> {
        binding_record(&self.reader(), project, comparison)
    }

    pub fn counterexample_reality_binding_by_run(
        &self,
        project: &str,
        run: &str,
    ) -> Result<Option<RealityComparisonBinding>> {
        let comparison: Option<String> = self
            .reader()
            .query_row(
                "SELECT comparison_id FROM crew_counterexample_reality_bindings
                 WHERE project_id=?1 AND reality_run_id=?2",
                params![project, run],
                |row| row.get(0),
            )
            .optional()?;
        match comparison {
            Some(comparison) => Ok(Some(binding_record(&self.reader(), project, &comparison)?)),
            None => Ok(None),
        }
    }

    /// Stores one immutable binding. A second binding for the same comparison or Reality run is refused.
    pub fn counterexample_insert_reality_binding(
        &self,
        binding: &RealityComparisonBinding,
    ) -> Result<()> {
        if binding.state != RealityBindingState::Bound || binding.evidence.is_some() {
            return Err(CoreError::Invalid(
                "A new Counterexamples Reality binding must start bound and without evidence."
                    .into(),
            ));
        }
        let digest = reality_binding_digest(&binding.identity)?;
        if binding.binding_digest != digest {
            return Err(CoreError::Invalid(
                "The Counterexamples Reality binding digest does not match its identity.".into(),
            ));
        }
        let record = encode(binding)?;
        let project = binding.identity.project_id.clone();
        let comparison = binding.identity.comparison_id.clone();
        let run = binding.identity.reality_run_id.clone();
        self.commit(|tx, _| {
            check(tx, &project)?;
            tx.execute(
                "INSERT INTO crew_counterexample_reality_bindings
                 (comparison_id, project_id, reality_run_id, state, binding_digest, record, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    comparison,
                    project,
                    run,
                    binding.state.as_str(),
                    digest,
                    record,
                    binding.created_at,
                    binding.updated_at,
                ],
            )
            .map_err(|error| {
                CoreError::Invalid(format!(
                    "This comparison or Reality run already has a binding: {error}."
                ))
            })?;
            audit(tx, &project, "reality.bind", &comparison)
        })
    }

    /// Marks a bound comparison ready for import once the independent gate receipts are stored.
    pub fn counterexample_mark_reality_binding_ready(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<RealityComparisonBinding> {
        let mut tx = self
            .write
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tx = tx.transaction()?;
        check(&tx, project)?;
        let mut binding = binding_record(&tx, project, comparison)?;
        if binding.state == RealityBindingState::Ready && binding.evidence.is_some() {
            tx.commit()?;
            return Ok(binding);
        }
        let receipts = receipt_record(&tx, project, comparison)?;
        if receipts.len() != binding.identity.mapping.len() {
            return Err(CoreError::Stale(
                "Every mapped candidate needs one independent gate receipt before import.".into(),
            ));
        }
        let mut digests = Vec::with_capacity(receipts.len());
        for entry in &binding.identity.mapping {
            let receipt = receipts
                .iter()
                .find(|receipt| receipt.candidate_id == entry.reality_candidate_id)
                .ok_or_else(|| {
                    CoreError::Stale(format!(
                        "No gate receipt exists for candidate {}.",
                        entry.reality_candidate_id
                    ))
                })?;
            if receipt.commit != entry.commit
                || receipt.tree != entry.tree
                || receipt.workspace != entry.workspace
                || receipt.comparison_candidate_id != entry.comparison_candidate_id
            {
                return Err(CoreError::Stale(format!(
                    "The gate receipt for candidate {} names another commit, tree or workspace.",
                    entry.reality_candidate_id
                )));
            }
            digests.push(receipt.digest.clone());
        }
        let evidence_digest = reality_binding_evidence_digest(&binding.binding_digest, &digests)?;
        let at = now();
        binding.state = RealityBindingState::Ready;
        binding.evidence = Some(RealityBindingEvidence {
            gate_receipt_digests: digests,
            evidence_digest,
            verified_at: at.clone(),
        });
        binding.updated_at = at;
        let record = encode(&binding)?;
        tx.execute(
            "UPDATE crew_counterexample_reality_bindings
             SET state=?3, record=?4, updated_at=?5 WHERE project_id=?1 AND comparison_id=?2",
            params![
                project,
                comparison,
                binding.state.as_str(),
                record,
                binding.updated_at
            ],
        )?;
        audit(&tx, project, "reality.ready", comparison)?;
        tx.commit()?;
        Ok(binding)
    }

    /// Stores one independent verifier receipt at the exact candidate commit/tree/workspace.
    /// Re-recording the identical receipt is harmless; a conflicting one is refused.
    pub fn counterexample_record_gate_receipt(&self, receipt: &GateReceipt) -> Result<()> {
        self.commit(|tx, _| insert_gate_receipt(tx, receipt))
    }

    /// Records a complete verifier batch in one transaction: either every mapped candidate's
    /// receipt is stored or none is. A failed or interrupted gate pass leaves no partial evidence.
    pub fn counterexample_record_gate_receipts(&self, receipts: &[GateReceipt]) -> Result<()> {
        let Some(first) = receipts.first() else {
            return Ok(());
        };
        if receipts.iter().any(|receipt| {
            receipt.project_id != first.project_id || receipt.comparison_id != first.comparison_id
        }) {
            return Err(CoreError::Invalid(
                "A gate receipt batch must belong to one project and comparison.".into(),
            ));
        }
        let project = first.project_id.clone();
        self.commit(|tx, _| {
            check(tx, &project)?;
            for receipt in receipts {
                insert_gate_receipt(tx, receipt)?;
            }
            Ok(())
        })
    }

    pub fn counterexample_gate_receipts(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<Vec<GateReceipt>> {
        receipt_record(&self.reader(), project, comparison)
    }

    /// Removes gate evidence (expiry/cleanup). A later import then refuses because the binding
    /// evidence digest no longer matches the stored receipts.
    pub fn counterexample_delete_gate_receipts(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project)?;
            tx.execute(
                "DELETE FROM crew_counterexample_gate_receipts WHERE project_id=?1 AND comparison_id=?2",
                params![project, comparison],
            )?;
            audit(tx, project, "reality.gates_removed", comparison)
        })
    }

    pub fn counterexample_delete_gate_receipt(
        &self,
        project: &str,
        comparison: &str,
        candidate: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            check(tx, project)?;
            tx.execute(
                "DELETE FROM crew_counterexample_gate_receipts
                 WHERE project_id=?1 AND comparison_id=?2 AND candidate_id=?3",
                params![project, comparison, candidate],
            )?;
            audit(tx, project, "reality.gate_removed", comparison)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::digest;
    use crate::error::CoreError;

    #[test]
    fn digest_surfaces_a_serialization_failure_instead_of_hashing_empty_bytes() {
        let unencodable = BTreeMap::from([((1u8, 2u8), 3u8)]);
        assert!(matches!(digest(&unencodable), Err(CoreError::Json(_))));
    }
}
