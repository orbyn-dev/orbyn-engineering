//! Typed, version-checked conversational workflow change proposals (#4444).
//!
//! ## Scope and persistence boundary
//! This slice is **zero-migration and in-memory runtime-scoped** (not persisted across daemon
//! restarts). It owns conversational request parsing, preview diffing, optimistic revision and
//! ledger-baseline verification, explicit person confirmation, and monotonic-revision undo over:
//! - `#4443`'s in-memory [`crate::crew::capacity::OperatingWindowLedger`] capacity overrides
//!   (`max_concurrent_workers`, `max_active_computers`, `max_cost_micros`), and
//! - runtime-scoped `permitted_models` and `scope_summary` workflow overrides.
//!
//! Natural-language requests never mutate live Crew settings directly.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, PoisonError};

pub use super::change_proposals_guard::parse_conversational_workflow_request;
use super::change_proposals_guard::{
    MAX_AFFECTED_RUNS, MAX_MODEL_CHARS, MAX_PERMITTED_MODELS, MAX_RUN_ID_CHARS, MAX_TEXT_CHARS,
    MAX_TIMEZONE_CHARS, check_policy_caps, check_unauthorized_expansion_text, clean_text,
    compute_diff,
};
pub use super::change_proposals_types::{
    AppliedChangeReceipt, ChangeProposalState, DEFAULT_POLICY_HARD_MAX_COMPUTERS,
    DEFAULT_POLICY_HARD_MAX_COST_MICROS, DEFAULT_POLICY_HARD_MAX_WORKERS, ProposalSourceOrigin,
    UndoneChangeReceipt, WorkflowChangeConfigSnapshot, WorkflowChangeError,
    WorkflowChangeFieldDiff, WorkflowChangePatch, WorkflowChangePolicy, WorkflowChangeProposal,
    WorkflowChangeProposalRequest,
};
use crate::app::Core;
use crate::crew::capacity::{CapacityLedgerSnapshot, OperatingWindowBudget, WindowOverride};

const MAX_RETAINED_PROPOSALS: usize = 256;

#[derive(Clone, PartialEq, Eq)]
struct LedgerBaseline {
    window_id: String,
    effective_budget: OperatingWindowBudget,
    active_override: Option<WindowOverride>,
}

impl LedgerBaseline {
    fn from_snapshot(snap: &CapacityLedgerSnapshot) -> Self {
        Self {
            window_id: snap.window_id.clone(),
            effective_budget: snap.effective_budget.clone(),
            active_override: snap.active_override.clone(),
        }
    }
}

#[derive(Clone)]
struct PriorConfigSnapshot {
    modified_capacity: bool,
    applied_window_id: String,
    applied_override_id: Option<String>,
    prior_window_override: Option<WindowOverride>,
    prior_permitted_models: Vec<String>,
    prior_scope_summary: String,
}

struct StoredProposal {
    proposal: WorkflowChangeProposal,
    baseline: LedgerBaseline,
    prior_snapshot: Option<PriorConfigSnapshot>,
}

struct ProjectWorkflowChangeInner {
    current_revision: u64,
    policy: WorkflowChangePolicy,
    permitted_models: Vec<String>,
    scope_summary: String,
    next_seq: u64,
    proposal_order: VecDeque<String>,
    proposals: HashMap<String, StoredProposal>,
}

impl Default for ProjectWorkflowChangeInner {
    fn default() -> Self {
        Self {
            current_revision: 1,
            policy: WorkflowChangePolicy::default(),
            permitted_models: Vec::new(),
            scope_summary: "default operating window".to_owned(),
            next_seq: 1,
            proposal_order: VecDeque::new(),
            proposals: HashMap::new(),
        }
    }
}

impl ProjectWorkflowChangeInner {
    fn insert_bounded(&mut self, proposal_id: String, stored: StoredProposal) {
        self.proposals.insert(proposal_id.clone(), stored);
        self.proposal_order.push_back(proposal_id);
        while self.proposals.len() > MAX_RETAINED_PROPOSALS {
            let evict_idx = self
                .proposal_order
                .iter()
                .position(|id| {
                    self.proposals.get(id).is_some_and(|s| {
                        matches!(
                            s.proposal.state,
                            ChangeProposalState::Rejected
                                | ChangeProposalState::Undone { .. }
                                | ChangeProposalState::Expired
                        )
                    })
                })
                .unwrap_or(0);
            if let Some(evicted_id) = self.proposal_order.remove(evict_idx) {
                self.proposals.remove(&evicted_id);
            } else {
                break;
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct ProjectWorkflowChangeState {
    inner: Mutex<ProjectWorkflowChangeInner>,
}

impl ProjectWorkflowChangeState {
    fn lock(&self) -> std::sync::MutexGuard<'_, ProjectWorkflowChangeInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn build_merged_override(
    proposal_id: &str,
    patch: &WorkflowChangePatch,
    base: Option<&WindowOverride>,
    expires_at_utc_ms: i64,
    reason: String,
    policy: &WorkflowChangePolicy,
) -> Result<WindowOverride, WorkflowChangeError> {
    let carries_prior_field = base.is_some_and(|o| {
        (patch.max_concurrent_workers.is_none() && o.max_concurrent_workers.is_some())
            || (patch.max_active_computers.is_none() && o.max_active_computers.is_some())
            || (patch.max_cost_micros.is_none() && o.max_cost_micros.is_some())
            || o.max_input_tokens.is_some()
            || o.max_output_tokens.is_some()
    });
    let effective_expires_at = match base {
        Some(o) if carries_prior_field => expires_at_utc_ms.min(o.expires_at_utc_ms),
        _ => expires_at_utc_ms,
    };
    let merged = WindowOverride {
        override_id: format!("wcp-ov-{proposal_id}"),
        expires_at_utc_ms: effective_expires_at,
        max_concurrent_workers: patch
            .max_concurrent_workers
            .or_else(|| base.and_then(|o| o.max_concurrent_workers)),
        max_active_computers: patch
            .max_active_computers
            .or_else(|| base.and_then(|o| o.max_active_computers)),
        max_input_tokens: base.and_then(|o| o.max_input_tokens),
        max_output_tokens: base.and_then(|o| o.max_output_tokens),
        max_cost_micros: patch
            .max_cost_micros
            .or_else(|| base.and_then(|o| o.max_cost_micros)),
        reason,
    };
    // Re-validate the merged effective override against current policy caps so a partial patch
    // can never carry forward an older limit that now exceeds lowered hard caps.
    check_policy_caps(
        &WorkflowChangePatch {
            max_concurrent_workers: merged.max_concurrent_workers,
            max_active_computers: merged.max_active_computers,
            max_cost_micros: merged.max_cost_micros,
            permitted_models: None,
            scope_summary: None,
        },
        policy,
    )?;
    Ok(merged)
}

impl Core {
    fn require_crew_preview(&self) -> Result<(), WorkflowChangeError> {
        self.crew_preview_only()
            .map_err(|_| WorkflowChangeError::PreviewDisabled)
    }

    /// Sets validated non-zero hard per-project policy ceilings for conversational workflow changes.
    pub fn crew_set_workflow_change_policy(
        &self,
        project_id: &str,
        policy: WorkflowChangePolicy,
    ) -> Result<(), WorkflowChangeError> {
        self.require_crew_preview()?;
        let project_id = clean_text("project_id", project_id, MAX_RUN_ID_CHARS)?;
        if policy.policy_hard_max_workers == 0
            || policy.policy_hard_max_computers == 0
            || policy.policy_hard_max_cost_micros == 0
        {
            return Err(WorkflowChangeError::InvalidProposal {
                reason: "Policy hard caps must all be greater than 0.".to_owned(),
            });
        }
        self.crew.workflow_change_state(&project_id).lock().policy = policy;
        Ok(())
    }

    pub fn crew_workflow_change_revision(&self, project_id: &str) -> u64 {
        self.crew
            .workflow_change_state(project_id)
            .lock()
            .current_revision
    }

    pub fn crew_workflow_change_config_snapshot(
        &self,
        project_id: &str,
        now_ms: i64,
    ) -> WorkflowChangeConfigSnapshot {
        let state = self.crew.workflow_change_state(project_id);
        let guard = state.lock();
        let cap = self.crew_window_capacity_snapshot(project_id, now_ms);
        WorkflowChangeConfigSnapshot {
            revision: guard.current_revision,
            permitted_models: guard.permitted_models.clone(),
            scope_summary: guard.scope_summary.clone(),
            effective_budget: cap.effective_budget,
            active_override: cap.active_override,
        }
    }

    pub fn crew_get_workflow_change_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
    ) -> Option<WorkflowChangeProposal> {
        self.crew
            .workflow_change_state(project_id)
            .lock()
            .proposals
            .get(proposal_id)
            .map(|s| s.proposal.clone())
    }

    /// Creates a reviewable, typed [`WorkflowChangeProposal`] without mutating live settings.
    pub fn create_workflow_change_proposal(
        &self,
        project_id: &str,
        request: WorkflowChangeProposalRequest,
        now_ms: i64,
    ) -> Result<WorkflowChangeProposal, WorkflowChangeError> {
        self.require_crew_preview()?;
        let project_id = clean_text("project_id", project_id, MAX_RUN_ID_CHARS)?;
        if request.source_origin != ProposalSourceOrigin::HumanChat {
            return Err(WorkflowChangeError::UntrustedSourceForbidden {
                source_origin: request.source_origin,
            });
        }
        let timezone = clean_text("timezone", &request.timezone, MAX_TIMEZONE_CHARS)?;
        let reason = clean_text("reason", &request.reason, MAX_TEXT_CHARS)?;
        check_unauthorized_expansion_text(&reason)?;
        if let Some(raw) = &request.raw_request_text {
            check_unauthorized_expansion_text(&clean_text(
                "raw_request_text",
                raw,
                MAX_TEXT_CHARS,
            )?)?;
        }
        if request.expires_at_utc_ms <= now_ms {
            return Err(WorkflowChangeError::InvalidProposal {
                reason: "expires_at_utc_ms must be in the future.".to_owned(),
            });
        }
        if request.affected_runs.len() > MAX_AFFECTED_RUNS {
            return Err(WorkflowChangeError::InvalidProposal {
                reason: format!("affected_runs exceeds {MAX_AFFECTED_RUNS}."),
            });
        }
        let affected_runs = request
            .affected_runs
            .iter()
            .map(|id| clean_text("affected_run", id, MAX_RUN_ID_CHARS))
            .collect::<Result<Vec<_>, _>>()?;

        let mut patch = request.patch;
        if let Some(summary) = &patch.scope_summary {
            let cleaned = clean_text("scope_summary", summary, MAX_TEXT_CHARS)?;
            check_unauthorized_expansion_text(&cleaned)?;
            patch.scope_summary = Some(cleaned);
        }
        if let Some(models) = &patch.permitted_models {
            if models.is_empty() || models.len() > MAX_PERMITTED_MODELS {
                return Err(WorkflowChangeError::InvalidProposal {
                    reason: format!(
                        "permitted_models must contain 1..={MAX_PERMITTED_MODELS} models."
                    ),
                });
            }
            let mut seen = HashSet::with_capacity(models.len());
            let mut cleaned_models = Vec::with_capacity(models.len());
            for m in models {
                let cleaned = clean_text("permitted_model", m, MAX_MODEL_CHARS)?;
                check_unauthorized_expansion_text(&cleaned)?;
                if seen.insert(cleaned.clone()) {
                    cleaned_models.push(cleaned);
                }
            }
            patch.permitted_models = Some(cleaned_models);
        }

        let state = self.crew.workflow_change_state(&project_id);
        let mut guard = state.lock();
        check_policy_caps(&patch, &guard.policy)?;

        let cap = self.crew_window_capacity_snapshot(&project_id, now_ms);
        let diff = compute_diff(
            &patch,
            &cap.effective_budget,
            &guard.permitted_models,
            &guard.scope_summary,
        );
        if diff.is_empty() {
            return Err(WorkflowChangeError::InvalidProposal {
                reason: "Proposal does not change any workflow setting.".to_owned(),
            });
        }

        let seq = guard.next_seq;
        guard.next_seq = guard.next_seq.saturating_add(1);
        let proposal_id = format!("wcp-{project_id}-{seq}");
        let proposal = WorkflowChangeProposal {
            proposal_id: proposal_id.clone(),
            project_id,
            source_origin: request.source_origin,
            base_revision: guard.current_revision,
            timezone,
            expires_at_utc_ms: request.expires_at_utc_ms,
            reason,
            patch,
            diff,
            affected_runs,
            state: ChangeProposalState::Pending,
        };
        guard.insert_bounded(
            proposal_id,
            StoredProposal {
                proposal: proposal.clone(),
                baseline: LedgerBaseline::from_snapshot(&cap),
                prior_snapshot: None,
            },
        );
        Ok(proposal)
    }

    /// Applies a pending proposal after verifying person actor, expiry, optimistic revision,
    /// and unchanged operating-window ledger baseline.
    pub fn apply_workflow_change_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
        expected_base_revision: u64,
        actor_is_person: bool,
        now_ms: i64,
    ) -> Result<AppliedChangeReceipt, WorkflowChangeError> {
        self.require_crew_preview()?;
        let project_id = clean_text("project_id", project_id, MAX_RUN_ID_CHARS)?;
        if !actor_is_person {
            return Err(WorkflowChangeError::PersonActorRequired);
        }
        let state = self.crew.workflow_change_state(&project_id);
        let mut guard = state.lock();
        let (current_revision, policy) = (guard.current_revision, guard.policy.clone());
        let stored = guard.proposals.get_mut(proposal_id).ok_or_else(|| {
            WorkflowChangeError::ProposalNotFound {
                proposal_id: proposal_id.to_owned(),
            }
        })?;
        if stored.proposal.source_origin != ProposalSourceOrigin::HumanChat {
            return Err(WorkflowChangeError::UntrustedSourceForbidden {
                source_origin: stored.proposal.source_origin,
            });
        }
        if !matches!(stored.proposal.state, ChangeProposalState::Pending) {
            return Err(WorkflowChangeError::InvalidStateTransition {
                proposal_id: proposal_id.to_owned(),
                current_state: stored.proposal.state.label(),
            });
        }
        if now_ms >= stored.proposal.expires_at_utc_ms {
            let expires_at_utc_ms = stored.proposal.expires_at_utc_ms;
            stored.proposal.state = ChangeProposalState::Expired;
            return Err(WorkflowChangeError::ProposalExpired {
                proposal_id: proposal_id.to_owned(),
                expires_at_utc_ms,
                now_ms,
            });
        }
        if current_revision != expected_base_revision
            || stored.proposal.base_revision != expected_base_revision
        {
            return Err(WorkflowChangeError::StaleProposalRevision {
                expected_revision: expected_base_revision,
                current_revision,
            });
        }
        let cap = self.crew_window_capacity_snapshot(&project_id, now_ms);
        if LedgerBaseline::from_snapshot(&cap) != stored.baseline {
            return Err(WorkflowChangeError::StaleProposalRevision {
                expected_revision: expected_base_revision,
                current_revision,
            });
        }
        check_policy_caps(&stored.proposal.patch, &policy)?;

        let (patch, expires_at_utc_ms, reason) = (
            stored.proposal.patch.clone(),
            stored.proposal.expires_at_utc_ms,
            stored.proposal.reason.clone(),
        );
        let modifies_capacity = patch.modifies_capacity();
        let merged_override = if modifies_capacity {
            Some(build_merged_override(
                proposal_id,
                &patch,
                cap.active_override.as_ref(),
                expires_at_utc_ms,
                reason,
                &policy,
            )?)
        } else {
            None
        };
        let prior_snapshot = PriorConfigSnapshot {
            modified_capacity: modifies_capacity,
            applied_window_id: cap.window_id,
            applied_override_id: merged_override.as_ref().map(|o| o.override_id.clone()),
            prior_window_override: cap.active_override,
            prior_permitted_models: guard.permitted_models.clone(),
            prior_scope_summary: guard.scope_summary.clone(),
        };
        if let Some(ov) = merged_override {
            self.crew_set_window_capacity_override(&project_id, ov);
        }
        if let Some(models) = patch.permitted_models {
            guard.permitted_models = models;
        }
        if let Some(summary) = patch.scope_summary {
            guard.scope_summary = summary;
        }

        let applied_revision = guard.current_revision.saturating_add(1);
        guard.current_revision = applied_revision;
        let undo_token = format!("undo-{proposal_id}-r{applied_revision}");
        if let Some(stored) = guard.proposals.get_mut(proposal_id) {
            stored.prior_snapshot = Some(prior_snapshot);
            stored.proposal.state = ChangeProposalState::Applied {
                applied_revision,
                undo_token: undo_token.clone(),
            };
        }
        Ok(AppliedChangeReceipt {
            proposal_id: proposal_id.to_owned(),
            applied_revision,
            undo_token,
        })
    }

    /// Rejects a pending, unexpired proposal without mutating live settings or bumping revision.
    pub fn reject_workflow_change_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
        actor_is_person: bool,
        now_ms: i64,
    ) -> Result<WorkflowChangeProposal, WorkflowChangeError> {
        self.require_crew_preview()?;
        let project_id = clean_text("project_id", project_id, MAX_RUN_ID_CHARS)?;
        if !actor_is_person {
            return Err(WorkflowChangeError::PersonActorRequired);
        }
        let state = self.crew.workflow_change_state(&project_id);
        let mut guard = state.lock();
        let stored = guard.proposals.get_mut(proposal_id).ok_or_else(|| {
            WorkflowChangeError::ProposalNotFound {
                proposal_id: proposal_id.to_owned(),
            }
        })?;
        if !matches!(stored.proposal.state, ChangeProposalState::Pending) {
            return Err(WorkflowChangeError::InvalidStateTransition {
                proposal_id: proposal_id.to_owned(),
                current_state: stored.proposal.state.label(),
            });
        }
        if now_ms >= stored.proposal.expires_at_utc_ms {
            let expires_at_utc_ms = stored.proposal.expires_at_utc_ms;
            stored.proposal.state = ChangeProposalState::Expired;
            return Err(WorkflowChangeError::ProposalExpired {
                proposal_id: proposal_id.to_owned(),
                expires_at_utc_ms,
                now_ms,
            });
        }
        stored.proposal.state = ChangeProposalState::Rejected;
        Ok(stored.proposal.clone())
    }

    /// Reverts an applied proposal as a new monotonic revision after verifying `undo_token`,
    /// revision, and operating-window ownership.
    pub fn undo_workflow_change_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
        expected_revision: u64,
        undo_token: &str,
        actor_is_person: bool,
        now_ms: i64,
    ) -> Result<UndoneChangeReceipt, WorkflowChangeError> {
        self.require_crew_preview()?;
        let project_id = clean_text("project_id", project_id, MAX_RUN_ID_CHARS)?;
        if !actor_is_person {
            return Err(WorkflowChangeError::PersonActorRequired);
        }
        let state = self.crew.workflow_change_state(&project_id);
        let mut guard = state.lock();
        let current_revision = guard.current_revision;
        let stored = guard.proposals.get_mut(proposal_id).ok_or_else(|| {
            WorkflowChangeError::ProposalNotFound {
                proposal_id: proposal_id.to_owned(),
            }
        })?;
        let ChangeProposalState::Applied {
            applied_revision,
            undo_token: expected_token,
        } = &stored.proposal.state
        else {
            return Err(WorkflowChangeError::InvalidStateTransition {
                proposal_id: proposal_id.to_owned(),
                current_state: stored.proposal.state.label(),
            });
        };
        if expected_token != undo_token {
            return Err(WorkflowChangeError::InvalidUndoToken {
                proposal_id: proposal_id.to_owned(),
            });
        }
        if current_revision != expected_revision || *applied_revision != expected_revision {
            return Err(WorkflowChangeError::StaleProposalRevision {
                expected_revision,
                current_revision,
            });
        }
        let prior = stored.prior_snapshot.as_ref().ok_or_else(|| {
            WorkflowChangeError::InvalidStateTransition {
                proposal_id: proposal_id.to_owned(),
                current_state: "applied_without_snapshot",
            }
        })?;
        if prior.modified_capacity {
            let cap = self.crew_window_capacity_snapshot(&project_id, now_ms);
            let external_override_replaced = cap.active_override.as_ref().is_some_and(|ov| {
                Some(ov.override_id.as_str()) != prior.applied_override_id.as_deref()
            });
            if cap.window_id != prior.applied_window_id || external_override_replaced {
                return Err(WorkflowChangeError::StaleProposalRevision {
                    expected_revision,
                    current_revision,
                });
            }
        }
        let prior = stored.prior_snapshot.take().ok_or_else(|| {
            WorkflowChangeError::InvalidStateTransition {
                proposal_id: proposal_id.to_owned(),
                current_state: "applied_without_snapshot",
            }
        })?;
        let undo_revision = current_revision.saturating_add(1);
        stored.proposal.state = ChangeProposalState::Undone { undo_revision };
        if prior.modified_capacity {
            match prior.prior_window_override {
                Some(ov) => self.crew_set_window_capacity_override(&project_id, ov),
                None => self
                    .crew
                    .window_capacity_ledger(&project_id)
                    .clear_override(),
            }
        }
        guard.permitted_models = prior.prior_permitted_models;
        guard.scope_summary = prior.prior_scope_summary;
        guard.current_revision = undo_revision;
        Ok(UndoneChangeReceipt {
            proposal_id: proposal_id.to_owned(),
            undo_revision,
        })
    }
}
