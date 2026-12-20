//! Types, policy enforcement, path-scope checks, and dependency validation for
//! isolated Crew delegation.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// Maximum permitted delegation nesting depth (enforced `<= 1` so workers can
/// never recursively escalate by spawning nested delegations).
pub const HARD_MAX_DELEGATION_DEPTH: u8 = 1;

/// An isolated Crew coding job proposal, explicitly distinct from a model
/// `orbyn_harness::ToolProposal`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrewJobProposal {
    pub task_id: String,
    pub owner_preset: String,
    pub branch: String,
    pub allowed_write_paths: Vec<String>,
    pub depends_on: Vec<String>,
    pub expected_revisions: BTreeMap<String, String>,
    pub estimated_cost_usd: f64,
    pub is_trivial: bool,
    pub depth: u8,
}

/// Host-owned delegation policy. A model cannot mint presets, widen write
/// scopes, raise the cost ceiling, or exceed [`HARD_MAX_DELEGATION_DEPTH`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrewDelegationPolicy {
    pub max_concurrent_workers: usize,
    pub allowed_presets: BTreeSet<String>,
    pub allowed_repo_paths: Vec<String>,
    pub max_total_cost_usd: f64,
    pub max_depth: u8,
}

impl CrewDelegationPolicy {
    /// Effective depth limit is always clamped to [`HARD_MAX_DELEGATION_DEPTH`].
    pub fn effective_max_depth(&self) -> u8 {
        self.max_depth.min(HARD_MAX_DELEGATION_DEPTH)
    }
}

/// Fail-closed policy, graph, revision, and receipt errors.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum CrewDelegationError {
    #[error("nested escalation denied for '{task_id}': depth {depth} >= {max_depth}")]
    NestedEscalationDenied {
        task_id: String,
        depth: u8,
        max_depth: u8,
    },
    #[error("roster preset '{owner_preset}' not allowed for '{task_id}'")]
    RosterPresetNotAllowed {
        task_id: String,
        owner_preset: String,
    },
    #[error("write scope widening denied for '{task_id}': '{path}'")]
    ScopeWideningDenied { task_id: String, path: String },
    #[error("cost ceiling exceeded: ${total_cost_usd:.4} > ${max_total_cost_usd:.4}")]
    CostCeilingExceeded {
        total_cost_usd: f64,
        max_total_cost_usd: f64,
    },
    #[error(
        "stale dependency revision for '{task_id}' on '{dependency_id}': expected '{expected}', observed {observed:?}"
    )]
    StaleDependencyRevision {
        task_id: String,
        dependency_id: String,
        expected: String,
        observed: Option<String>,
    },
    #[error("unknown dependency '{dependency_id}' referenced by task '{task_id}'")]
    UnknownDependency {
        task_id: String,
        dependency_id: String,
    },
    #[error("dependency cycle detected among tasks: {task_ids:?}")]
    DependencyCycle { task_ids: Vec<String> },
    #[error("duplicate task_id '{0}' in delegation batch")]
    DuplicateTaskId(String),
    #[error("max_concurrent_workers must be at least 1 for non-trivial delegation")]
    InvalidConcurrencyLimit,
    #[error("step receipt error: {0}")]
    ReceiptError(String),
}

/// Execution outcome returned by a [`CrewWorkerExecutor`] for one isolated task.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CrewJobOutcome {
    Completed {
        observed_revision: String,
        verified_result: String,
        spend_usd: f64,
    },
    Failed(String),
    Cancelled,
    AccessRevoked,
}

/// Truthful terminal status of a delegated job in [`CrewDelegationReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrewJobStatus {
    Completed,
    Failed(String),
    Cancelled,
    AccessRevoked,
    HeldUnknown,
    NotDispatched,
    BlockedByDependency(String),
}

/// Per-job audit record included in [`CrewDelegationReport`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrewJobReport {
    pub task_id: String,
    pub owner: String,
    pub branch: String,
    pub dependencies: Vec<String>,
    pub observed_revision: Option<String>,
    pub verified_result: Option<String>,
    pub spend_usd: f64,
    pub status: CrewJobStatus,
}

/// Truthful execution report for a delegated Crew batch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrewDelegationReport {
    pub jobs: Vec<CrewJobReport>,
    pub measured_max_concurrent: usize,
    pub workers_spawned: usize,
    pub total_spend_usd: f64,
    pub unresolved_tasks: Vec<String>,
}

/// Result of planning and executing a batch of [`CrewJobProposal`]s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DelegationPlan {
    /// Trivial work stays inline with zero workers allocated.
    InlineNoWorker { task_ids: Vec<String> },
    /// Non-trivial work executed through isolated Crew workers.
    Delegated(CrewDelegationReport),
}

/// Execution context passed to [`CrewWorkerExecutor::execute`].
#[derive(Clone, Debug)]
pub struct CrewJobContext {
    pub run_id: String,
    pub proposal: CrewJobProposal,
    pub dependency_revisions: BTreeMap<String, String>,
    pub dependency_results: BTreeMap<String, String>,
    pub cancel: CancellationToken,
}

/// Trait implemented by an isolated Crew worker runner (worktree/branch host).
#[async_trait]
pub trait CrewWorkerExecutor: Send + Sync {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome;
}

/// Lock-free revocation signal that immediately wakes the coordinator and
/// cancels in-flight or pending delegated jobs.
#[derive(Clone, Default)]
pub struct AccessRevocationHandle {
    revoked: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl AccessRevocationHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }

    pub async fn notified(&self) {
        let fut = self.notify.notified();
        tokio::pin!(fut);
        fut.as_mut().enable();
        if self.is_revoked() {
            return;
        }
        fut.await;
    }
}

/// Idempotent per-`task_id` completion deduplicator.
#[derive(Clone, Debug, Default)]
pub struct CompletionLedger {
    settled: BTreeMap<String, CrewJobReport>,
}

impl CompletionLedger {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `report` for `report.task_id` at most once. Returns `true` on
    /// first delivery and `false` on duplicate delivery.
    pub fn record_once(&mut self, report: CrewJobReport) -> bool {
        if self.settled.contains_key(&report.task_id) {
            return false;
        }
        self.settled.insert(report.task_id.clone(), report);
        true
    }

    pub fn get(&self, task_id: &str) -> Option<&CrewJobReport> {
        self.settled.get(task_id)
    }
}

/// Normalizes a relative repository path in a cross-platform way.
/// Returns `None` for empty, absolute, drive-qualified, or `..`-traversing paths.
pub fn normalize_repo_path(raw: &str) -> Option<String> {
    let unified = raw.trim().replace('\\', "/");
    if unified.is_empty() || unified.starts_with('/') {
        return None;
    }
    let bytes = unified.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }

    let mut parts = Vec::new();
    for segment in unified.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return None,
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Some(".".into());
    }
    Some(parts.join("/"))
}

pub(super) fn scopes_overlap(a: &[String], b: &[String]) -> bool {
    a.iter().any(|pa| {
        b.iter().any(|pb| {
            pa == "."
                || pb == "."
                || pa == pb
                || pa.starts_with(&format!("{pb}/"))
                || pb.starts_with(&format!("{pa}/"))
        })
    })
}

fn is_within_allowed_scope(path: &str, allowed_roots: &[String]) -> bool {
    !allowed_roots.is_empty()
        && allowed_roots
            .iter()
            .any(|root| root == "." || path == root || path.starts_with(&format!("{root}/")))
}

pub(super) fn validate_proposals(
    policy: &CrewDelegationPolicy,
    proposals: &[CrewJobProposal],
) -> Result<BTreeMap<String, Vec<String>>, CrewDelegationError> {
    if policy.max_concurrent_workers == 0 {
        return Err(CrewDelegationError::InvalidConcurrencyLimit);
    }
    let effective_max_depth = policy.effective_max_depth();
    let allowed_roots: Vec<String> = policy
        .allowed_repo_paths
        .iter()
        .filter_map(|p| normalize_repo_path(p))
        .collect();

    let mut seen_ids = BTreeSet::new();
    let mut normalized_map = BTreeMap::new();
    let mut total_estimated_cost = 0.0;

    for proposal in proposals {
        if !seen_ids.insert(proposal.task_id.clone()) {
            return Err(CrewDelegationError::DuplicateTaskId(
                proposal.task_id.clone(),
            ));
        }
        if proposal.depth >= effective_max_depth {
            return Err(CrewDelegationError::NestedEscalationDenied {
                task_id: proposal.task_id.clone(),
                depth: proposal.depth,
                max_depth: effective_max_depth,
            });
        }
        if !policy.allowed_presets.contains(&proposal.owner_preset) {
            return Err(CrewDelegationError::RosterPresetNotAllowed {
                task_id: proposal.task_id.clone(),
                owner_preset: proposal.owner_preset.clone(),
            });
        }

        let mut norm_paths = Vec::with_capacity(proposal.allowed_write_paths.len());
        for raw in &proposal.allowed_write_paths {
            let Some(norm) =
                normalize_repo_path(raw).filter(|n| is_within_allowed_scope(n, &allowed_roots))
            else {
                return Err(CrewDelegationError::ScopeWideningDenied {
                    task_id: proposal.task_id.clone(),
                    path: raw.clone(),
                });
            };
            norm_paths.push(norm);
        }
        normalized_map.insert(proposal.task_id.clone(), norm_paths);

        if !proposal.estimated_cost_usd.is_finite() || proposal.estimated_cost_usd < 0.0 {
            return Err(CrewDelegationError::CostCeilingExceeded {
                total_cost_usd: f64::INFINITY,
                max_total_cost_usd: policy.max_total_cost_usd,
            });
        }
        total_estimated_cost += proposal.estimated_cost_usd;
    }

    if !policy.max_total_cost_usd.is_finite()
        || policy.max_total_cost_usd < 0.0
        || total_estimated_cost > policy.max_total_cost_usd
    {
        return Err(CrewDelegationError::CostCeilingExceeded {
            total_cost_usd: total_estimated_cost,
            max_total_cost_usd: policy.max_total_cost_usd,
        });
    }

    for proposal in proposals {
        for dep in &proposal.depends_on {
            if !seen_ids.contains(dep) {
                return Err(CrewDelegationError::UnknownDependency {
                    task_id: proposal.task_id.clone(),
                    dependency_id: dep.clone(),
                });
            }
        }
    }

    detect_dependency_cycle(proposals)?;
    Ok(normalized_map)
}

fn detect_dependency_cycle(proposals: &[CrewJobProposal]) -> Result<(), CrewDelegationError> {
    let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();

    for p in proposals {
        indegree.entry(p.task_id.as_str()).or_insert(0);
        for dep in &p.depends_on {
            *indegree.entry(p.task_id.as_str()).or_insert(0) += 1;
            dependents
                .entry(dep.as_str())
                .or_default()
                .push(p.task_id.as_str());
        }
    }

    let mut queue: VecDeque<&str> = indegree
        .iter()
        .filter(|&(_, &deg)| deg == 0)
        .map(|(&id, _)| id)
        .collect();
    let mut visited = 0usize;

    while let Some(node) = queue.pop_front() {
        visited += 1;
        if let Some(children) = dependents.get(node) {
            for &child in children {
                if let Some(deg) = indegree.get_mut(child) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }
    }

    if visited != proposals.len() {
        let task_ids = indegree
            .into_iter()
            .filter(|&(_, deg)| deg > 0)
            .map(|(id, _)| id.to_owned())
            .collect();
        return Err(CrewDelegationError::DependencyCycle { task_ids });
    }
    Ok(())
}
