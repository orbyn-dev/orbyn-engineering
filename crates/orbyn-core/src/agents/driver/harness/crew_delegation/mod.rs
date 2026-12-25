//! Isolated Crew delegation coordinator for harness turns.
//!
//! Explicitly separates delegated coding jobs ([`CrewJobProposal`]) from model
//! tool proposals (`orbyn_harness::ToolProposal`), enforces host-owned roster,
//! repository write-scope, cost, and nesting-depth boundaries, serializes
//! overlapping write scopes while allowing disjoint tasks to overlap, gates
//! dependent review jobs on non-stale upstream revisions, and integrates
//! durable [`StepReceiptCoordinator`] reconciliation across restarts.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use orbyn_harness::{ReconciliationAction, StepReceiptKey, StepReceiptState};
use serde_json::json;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::receipts::StepReceiptCoordinator;

pub mod policy;
pub use policy::{
    AccessRevocationHandle, CompletionLedger, CrewDelegationError, CrewDelegationPolicy,
    CrewDelegationReport, CrewJobContext, CrewJobOutcome, CrewJobProposal, CrewJobReport,
    CrewJobStatus, CrewWorkerExecutor, DelegationPlan, HARD_MAX_DELEGATION_DEPTH,
    normalize_repo_path,
};

#[cfg(test)]
mod resilience_tests;
#[cfg(test)]
mod tests;

const CREW_DELEGATE_TOOL_NAME: &str = "crew_delegate";

struct ActiveWorkerGuard {
    active: Arc<AtomicUsize>,
}

impl ActiveWorkerGuard {
    fn enter(active: Arc<AtomicUsize>, high_water: &AtomicUsize) -> Self {
        let now_active = active.fetch_add(1, Ordering::SeqCst) + 1;
        high_water.fetch_max(now_active, Ordering::SeqCst);
        Self { active }
    }
}

impl Drop for ActiveWorkerGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskState {
    Pending,
    Running,
    Done,
}

struct DispatchedMeta {
    key: StepReceiptKey,
    digest: String,
}

/// Coordinates policy enforcement, write-scope serialization, dependency gating,
/// crash-safe step receipts, cancellation, and revocation for Crew jobs.
pub struct CrewDelegationCoordinator {
    policy: CrewDelegationPolicy,
    receipts: Option<StepReceiptCoordinator>,
    revocation: AccessRevocationHandle,
}

impl CrewDelegationCoordinator {
    pub fn new(policy: CrewDelegationPolicy) -> Self {
        Self {
            policy,
            receipts: None,
            revocation: AccessRevocationHandle::new(),
        }
    }

    pub fn with_receipts(mut self, receipts: StepReceiptCoordinator) -> Self {
        self.receipts = Some(receipts);
        self
    }

    pub fn with_revocation(mut self, revocation: AccessRevocationHandle) -> Self {
        self.revocation = revocation;
        self
    }

    /// Plans and executes `proposals` under the host-owned [`CrewDelegationPolicy`].
    pub async fn execute(
        &self,
        run_id: &str,
        proposals: Vec<CrewJobProposal>,
        executor: Arc<dyn CrewWorkerExecutor>,
        parent_cancel: CancellationToken,
    ) -> Result<DelegationPlan, CrewDelegationError> {
        if proposals.is_empty() || proposals.iter().all(|p| p.is_trivial) {
            return Ok(DelegationPlan::InlineNoWorker {
                task_ids: proposals.into_iter().map(|p| p.task_id).collect(),
            });
        }

        let normalized_paths = policy::validate_proposals(&self.policy, &proposals)?;
        let max_workers = self.policy.max_concurrent_workers;

        let mut states: BTreeMap<String, TaskState> = proposals
            .iter()
            .map(|p| (p.task_id.clone(), TaskState::Pending))
            .collect();
        let mut ledger = CompletionLedger::new();
        let mut unresolved = Vec::new();
        let mut receipt_meta: BTreeMap<String, DispatchedMeta> = BTreeMap::new();

        self.reconcile_existing_receipts(
            run_id,
            &proposals,
            &mut states,
            &mut ledger,
            &mut unresolved,
        )?;

        let child_cancel = parent_cancel.child_token();
        let active_workers = Arc::new(AtomicUsize::new(0));
        let measured_max = Arc::new(AtomicUsize::new(0));
        let mut workers_spawned: usize = 0;
        let mut cumulative_spend_usd: f64 = 0.0;
        let mut running_scopes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut join_set: JoinSet<(String, CrewJobOutcome)> = JoinSet::new();
        let mut join_task_ids: BTreeMap<tokio::task::Id, String> = BTreeMap::new();

        let mut cancel_handled = false;
        let mut revoke_handled = false;
        let mut budget_exceeded = false;

        loop {
            if parent_cancel.is_cancelled() && !cancel_handled {
                cancel_handled = true;
                child_cancel.cancel();
                settle_pending(
                    &proposals,
                    &mut states,
                    &mut ledger,
                    &mut unresolved,
                    CrewJobStatus::Cancelled,
                );
            }
            if self.revocation.is_revoked() && !revoke_handled {
                revoke_handled = true;
                child_cancel.cancel();
                settle_pending(
                    &proposals,
                    &mut states,
                    &mut ledger,
                    &mut unresolved,
                    CrewJobStatus::AccessRevoked,
                );
            }
            if cumulative_spend_usd > self.policy.max_total_cost_usd && !budget_exceeded {
                budget_exceeded = true;
                settle_pending(
                    &proposals,
                    &mut states,
                    &mut ledger,
                    &mut unresolved,
                    CrewJobStatus::Failed("runtime cost ceiling exceeded".into()),
                );
            }

            if !cancel_handled && !revoke_handled && !budget_exceeded {
                let mut stale_error: Option<CrewDelegationError> = None;

                // Scan to a fixed point so reverse-ordered blocked dependents
                // (e.g., [C -> B, B -> A] when A fails) cascade immediately.
                loop {
                    let mut progressed = false;

                    for (idx, proposal) in proposals.iter().enumerate() {
                        if states.get(&proposal.task_id) != Some(&TaskState::Pending) {
                            continue;
                        }

                        match check_dependencies(proposal, &ledger) {
                            DepCheck::Waiting => continue,
                            DepCheck::Blocked(dep_id) => {
                                states.insert(proposal.task_id.clone(), TaskState::Done);
                                unresolved.push(proposal.task_id.clone());
                                ledger.record_once(report_with_status(
                                    proposal,
                                    CrewJobStatus::BlockedByDependency(dep_id),
                                ));
                                progressed = true;
                            }
                            DepCheck::Stale(err) => {
                                stale_error = Some(err);
                                break;
                            }
                            DepCheck::Ready { revisions, results } => {
                                if running_scopes.len() >= max_workers {
                                    continue;
                                }
                                let candidate_paths = normalized_paths
                                    .get(&proposal.task_id)
                                    .map(Vec::as_slice)
                                    .unwrap_or(&[]);
                                if running_scopes
                                    .values()
                                    .any(|active| policy::scopes_overlap(active, candidate_paths))
                                {
                                    continue;
                                }
                                if self.revocation.is_revoked() {
                                    revoke_handled = true;
                                    child_cancel.cancel();
                                    settle_pending(
                                        &proposals,
                                        &mut states,
                                        &mut ledger,
                                        &mut unresolved,
                                        CrewJobStatus::AccessRevoked,
                                    );
                                    break;
                                }

                                if let Some(meta) =
                                    self.persist_and_dispatch_receipt(run_id, idx as u32, proposal)?
                                {
                                    receipt_meta.insert(proposal.task_id.clone(), meta);
                                }

                                states.insert(proposal.task_id.clone(), TaskState::Running);
                                running_scopes
                                    .insert(proposal.task_id.clone(), candidate_paths.to_vec());
                                workers_spawned += 1;

                                let exec = Arc::clone(&executor);
                                let active = Arc::clone(&active_workers);
                                let high_water = Arc::clone(&measured_max);
                                let task_id = proposal.task_id.clone();
                                let ctx = CrewJobContext {
                                    run_id: run_id.to_owned(),
                                    proposal: proposal.clone(),
                                    dependency_revisions: revisions,
                                    dependency_results: results,
                                    cancel: child_cancel.child_token(),
                                };

                                let abort = join_set.spawn(async move {
                                    let _guard = ActiveWorkerGuard::enter(active, &high_water);
                                    let outcome = exec.execute(ctx).await;
                                    (task_id, outcome)
                                });
                                join_task_ids.insert(abort.id(), proposal.task_id.clone());
                                progressed = true;
                            }
                        }
                    }

                    if stale_error.is_some() || revoke_handled || !progressed {
                        break;
                    }
                }

                if let Some(err) = stale_error {
                    child_cancel.cancel();
                    while join_set.join_next().await.is_some() {}
                    return Err(err);
                }
            }

            // Never enter `select!` with zero active workers.
            if running_scopes.is_empty() {
                break;
            }

            tokio::select! {
                Some(joined) = join_set.join_next_with_id() => {
                    let (task_id, raw_outcome) = match joined {
                        Ok((id, (task_id, outcome))) => {
                            join_task_ids.remove(&id);
                            (task_id, outcome)
                        }
                        Err(join_err) => {
                            let Some(task_id) = join_task_ids.remove(&join_err.id()) else {
                                continue;
                            };
                            let outcome = if join_err.is_panic() {
                                CrewJobOutcome::Failed("worker panicked".into())
                            } else if revoke_handled || self.revocation.is_revoked() {
                                CrewJobOutcome::AccessRevoked
                            } else {
                                CrewJobOutcome::Cancelled
                            };
                            (task_id, outcome)
                        }
                    };
                    let outcome = if (revoke_handled || self.revocation.is_revoked())
                        && matches!(raw_outcome, CrewJobOutcome::Cancelled)
                    {
                        CrewJobOutcome::AccessRevoked
                    } else {
                        raw_outcome
                    };
                    running_scopes.remove(&task_id);
                    if let Some(proposal) = proposals.iter().find(|p| p.task_id == task_id) {
                        let report = outcome_to_report(proposal, outcome);
                        if ledger.record_once(report.clone()) {
                            states.insert(task_id.clone(), TaskState::Done);
                            cumulative_spend_usd += report.spend_usd;
                            if !matches!(report.status, CrewJobStatus::Completed) {
                                unresolved.push(task_id.clone());
                            }
                            if let Some(meta) = receipt_meta.get(&task_id) {
                                self.finalize_receipt(meta, &report)?;
                            }
                        }
                    }
                }
                _ = parent_cancel.cancelled(), if !cancel_handled => {
                    cancel_handled = true;
                    child_cancel.cancel();
                    settle_pending(&proposals, &mut states, &mut ledger, &mut unresolved, CrewJobStatus::Cancelled);
                }
                _ = self.revocation.notified(), if !revoke_handled => {
                    revoke_handled = true;
                    child_cancel.cancel();
                    settle_pending(&proposals, &mut states, &mut ledger, &mut unresolved, CrewJobStatus::AccessRevoked);
                }
            }
        }

        while join_set.join_next().await.is_some() {}

        let mut jobs = Vec::with_capacity(proposals.len());
        let mut total_spend_usd = 0.0;
        for proposal in &proposals {
            if let Some(report) = ledger.get(&proposal.task_id) {
                total_spend_usd += report.spend_usd;
                jobs.push(report.clone());
            }
        }

        Ok(DelegationPlan::Delegated(CrewDelegationReport {
            jobs,
            measured_max_concurrent: measured_max.load(Ordering::SeqCst),
            workers_spawned,
            total_spend_usd,
            unresolved_tasks: unresolved,
        }))
    }

    fn reconcile_existing_receipts(
        &self,
        run_id: &str,
        proposals: &[CrewJobProposal],
        states: &mut BTreeMap<String, TaskState>,
        ledger: &mut CompletionLedger,
        unresolved: &mut Vec<String>,
    ) -> Result<(), CrewDelegationError> {
        let Some(receipts) = &self.receipts else {
            return Ok(());
        };
        let actions = receipts
            .reconcile_run(run_id)
            .map_err(|e| CrewDelegationError::ReceiptError(e.to_string()))?;

        for action in actions {
            match action {
                ReconciliationAction::ReplayVerified(record) => {
                    if record.tool_name != CREW_DELEGATE_TOOL_NAME {
                        continue;
                    }
                    let Some(proposal) = proposals.iter().find(|p| p.task_id == record.key.call_id)
                    else {
                        continue;
                    };
                    let status = match record.state {
                        StepReceiptState::Completed => CrewJobStatus::Completed,
                        StepReceiptState::Denied => CrewJobStatus::AccessRevoked,
                        _ => CrewJobStatus::Failed(
                            record
                                .redacted_result
                                .clone()
                                .unwrap_or_else(|| "failed before restart".into()),
                        ),
                    };
                    if !matches!(status, CrewJobStatus::Completed) {
                        unresolved.push(proposal.task_id.clone());
                    }
                    states.insert(proposal.task_id.clone(), TaskState::Done);
                    let mut report = report_with_status(proposal, status);
                    report.observed_revision = record.observed_revision;
                    report.verified_result = record.redacted_result;
                    ledger.record_once(report);
                }
                ReconciliationAction::HoldUnknown(record)
                | ReconciliationAction::MarkNotDispatched(record) => {
                    if record.tool_name != CREW_DELEGATE_TOOL_NAME {
                        continue;
                    }
                    let Some(proposal) = proposals.iter().find(|p| p.task_id == record.key.call_id)
                    else {
                        continue;
                    };
                    let status = if record.state == StepReceiptState::Intent {
                        CrewJobStatus::NotDispatched
                    } else {
                        CrewJobStatus::HeldUnknown
                    };
                    states.insert(proposal.task_id.clone(), TaskState::Done);
                    unresolved.push(proposal.task_id.clone());
                    ledger.record_once(report_with_status(proposal, status));
                }
            }
        }
        Ok(())
    }

    fn persist_and_dispatch_receipt(
        &self,
        run_id: &str,
        step_index: u32,
        proposal: &CrewJobProposal,
    ) -> Result<Option<DispatchedMeta>, CrewDelegationError> {
        let Some(receipts) = &self.receipts else {
            return Ok(None);
        };
        let key = StepReceiptKey {
            run_id: run_id.to_owned(),
            step_index,
            call_id: proposal.task_id.clone(),
        };
        let args = json!({
            "task_id": proposal.task_id,
            "owner_preset": proposal.owner_preset,
            "branch": proposal.branch,
            "allowed_write_paths": proposal.allowed_write_paths,
            "depends_on": proposal.depends_on,
        });
        let record = receipts
            .persist_intent(key.clone(), CREW_DELEGATE_TOOL_NAME, &args, 1, None)
            .map_err(|e| CrewDelegationError::ReceiptError(e.to_string()))?;
        receipts
            .mark_dispatched(&key, &record.request_digest)
            .map_err(|e| CrewDelegationError::ReceiptError(e.to_string()))?;
        Ok(Some(DispatchedMeta {
            key,
            digest: record.request_digest,
        }))
    }

    fn finalize_receipt(
        &self,
        meta: &DispatchedMeta,
        report: &CrewJobReport,
    ) -> Result<(), CrewDelegationError> {
        let Some(receipts) = &self.receipts else {
            return Ok(());
        };
        let state = match &report.status {
            CrewJobStatus::Completed => StepReceiptState::Completed,
            CrewJobStatus::AccessRevoked => StepReceiptState::Denied,
            CrewJobStatus::Failed(_)
            | CrewJobStatus::Cancelled
            | CrewJobStatus::BlockedByDependency(_) => StepReceiptState::Failed,
            CrewJobStatus::HeldUnknown | CrewJobStatus::NotDispatched => StepReceiptState::Unknown,
        };
        let result_text = match &report.status {
            CrewJobStatus::Completed => report.verified_result.as_deref(),
            CrewJobStatus::Failed(msg) => Some(msg.as_str()),
            CrewJobStatus::Cancelled => Some("cancelled"),
            CrewJobStatus::AccessRevoked => Some("access_revoked"),
            CrewJobStatus::BlockedByDependency(dep) => Some(dep.as_str()),
            CrewJobStatus::HeldUnknown | CrewJobStatus::NotDispatched => None,
        };
        receipts
            .record_outcome(
                &meta.key,
                &meta.digest,
                state,
                result_text,
                report.observed_revision.as_deref(),
            )
            .map_err(|e| CrewDelegationError::ReceiptError(e.to_string()))?;
        Ok(())
    }
}

enum DepCheck {
    Waiting,
    Blocked(String),
    Stale(CrewDelegationError),
    Ready {
        revisions: BTreeMap<String, String>,
        results: BTreeMap<String, String>,
    },
}

fn check_dependencies(proposal: &CrewJobProposal, ledger: &CompletionLedger) -> DepCheck {
    let mut revisions = BTreeMap::new();
    let mut results = BTreeMap::new();

    for dep_id in &proposal.depends_on {
        let Some(dep_report) = ledger.get(dep_id) else {
            return DepCheck::Waiting;
        };
        if !matches!(dep_report.status, CrewJobStatus::Completed) {
            return DepCheck::Blocked(dep_id.clone());
        }
        if let Some(expected_rev) = proposal.expected_revisions.get(dep_id) {
            let observed = dep_report.observed_revision.as_deref();
            if expected_rev.is_empty() || observed != Some(expected_rev.as_str()) {
                return DepCheck::Stale(CrewDelegationError::StaleDependencyRevision {
                    task_id: proposal.task_id.clone(),
                    dependency_id: dep_id.clone(),
                    expected: expected_rev.clone(),
                    observed: dep_report.observed_revision.clone(),
                });
            }
        }
        let Some(rev) = dep_report
            .observed_revision
            .as_ref()
            .filter(|r| !r.is_empty())
        else {
            return DepCheck::Stale(CrewDelegationError::StaleDependencyRevision {
                task_id: proposal.task_id.clone(),
                dependency_id: dep_id.clone(),
                expected: "<non-empty revision>".into(),
                observed: dep_report.observed_revision.clone(),
            });
        };
        revisions.insert(dep_id.clone(), rev.clone());
        if let Some(res) = &dep_report.verified_result {
            results.insert(dep_id.clone(), res.clone());
        }
    }

    DepCheck::Ready { revisions, results }
}

fn settle_pending(
    proposals: &[CrewJobProposal],
    states: &mut BTreeMap<String, TaskState>,
    ledger: &mut CompletionLedger,
    unresolved: &mut Vec<String>,
    status: CrewJobStatus,
) {
    for proposal in proposals {
        if states.get(&proposal.task_id) == Some(&TaskState::Pending) {
            states.insert(proposal.task_id.clone(), TaskState::Done);
            unresolved.push(proposal.task_id.clone());
            ledger.record_once(report_with_status(proposal, status.clone()));
        }
    }
}

fn report_with_status(proposal: &CrewJobProposal, status: CrewJobStatus) -> CrewJobReport {
    CrewJobReport {
        task_id: proposal.task_id.clone(),
        owner: proposal.owner_preset.clone(),
        branch: proposal.branch.clone(),
        dependencies: proposal.depends_on.clone(),
        observed_revision: None,
        verified_result: None,
        spend_usd: 0.0,
        status,
    }
}

fn outcome_to_report(proposal: &CrewJobProposal, outcome: CrewJobOutcome) -> CrewJobReport {
    match outcome {
        CrewJobOutcome::Completed {
            observed_revision,
            verified_result,
            spend_usd,
        } => {
            let mut report = report_with_status(proposal, CrewJobStatus::Completed);
            report.observed_revision = Some(observed_revision);
            report.verified_result = Some(verified_result);
            report.spend_usd = if spend_usd.is_finite() && spend_usd >= 0.0 {
                spend_usd
            } else {
                0.0
            };
            report
        }
        CrewJobOutcome::Failed(msg) => report_with_status(proposal, CrewJobStatus::Failed(msg)),
        CrewJobOutcome::Cancelled => report_with_status(proposal, CrewJobStatus::Cancelled),
        CrewJobOutcome::AccessRevoked => report_with_status(proposal, CrewJobStatus::AccessRevoked),
    }
}
