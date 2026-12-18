//! Observation-only Chief wake instrumentation (Order 4 Slice A).
//!
//! Before an existing automatic Chief wake enqueue, this compares a bounded, clock-free plan
//! fingerprint with the in-memory baseline from the last successful automatic wake for the same
//! project and thread. It records closed reason codes and bounded counts only: one in-memory
//! record per candidate and one `tracing` info event target `crew::wake_observe`.
//!
//! It never suppresses or changes an enqueue, prompt, cap, budget, pause or rollback; it never
//! writes wake state, goals, queues, audit, thread events or settings; it never persists
//! anything; it never starts a model call or an engine; and it reads no timestamps, progress
//! counters or clock-derived values into equality. Unknown, oversized or unreadable state fails
//! open: the existing wake path runs unchanged.
//!
//! Classification ownership: `active_work` is the sorted `(task, bot, step?, state, origin,
//! batch?, depth)` tuple for active channel entries (constant state `active`) and live goal
//! attempts; drain phase, progress counters, waiting-approval flags and per-run budgets are
//! excluded. `leases` owns channel owned paths/worktree/is-writer and formal recorded lease states;
//! `approvals` owns approval row identity/state; `budget` owns the effective wake cap and configured
//! turn budgets; `delivered_results` is the candidate trigger identity (batch outcomes, pending CI,
//! review notice key, formal result id/state/held-message presence, counterexample, idle/protected)
//! plus formal goal/lease context, while attempt terminal states are also covered by
//! `goal_revision`.
//!
//! Bounds: 256 baselines, 64 projects, 512 records, 64 active entries, 200 approval rows,
//! 65 approval threads (active cap + target), 128 lease rows, 24 trigger parts, 4096 trigger bytes,
//! 1024 guidance targets (bounded guidance map; eviction prefers a target without a baseline and may
//! conservatively reset an epoch, never causing false redundancy). Eviction is deterministic
//! oldest-sequence with key tie-break; trigger over-cap fails open as `unavailable`/`trigger_missing`.
//!
//! Baseline invalidation: `clear_crew_channel_wakes`, `stop_all_channel_bots`, archive retirement and
//! `close_lead` invalidate the parent and helper children; a single-bot stop takes effect at
//! settlement, and a stop-only batch is dropped without a candidate. The channel `on_stop_all`
//! callback clears/persists wake state without invalidating; its current callers invalidate first, a
//! latent gap only. The probe runs synchronously before the existing enqueue and never postpones,
//! retries or makes a wake conditional. A missing target thread returns a disabled pending (no
//! candidate) intentionally; the test-only global baseline count is documented at its accessor.
mod commit;
mod projection;
pub(in crate::crew) mod suppression;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use crate::crew::channel_wake::ReadyWake;

const OBSERVATION_SCHEMA: u8 = 1;
const MAX_TARGET_BASELINES: usize = 256;
const MAX_PROJECT_COUNTERS: usize = 64;
const MAX_OBSERVATION_RECORDS: usize = 512;
const MAX_GUIDANCE_TARGETS: usize = 1024;
const MAX_ACTIVE_ENTRIES: usize = 64;
const MAX_APPROVAL_ROWS: usize = 200;
const MAX_APPROVAL_THREADS: usize = MAX_ACTIVE_ENTRIES + 1;
const MAX_LEASE_ROWS: usize = 128;
const MAX_TRIGGER_PARTS: usize = 24;
const MAX_TRIGGER_BYTES: usize = 4096;
/// Closed Order 4 F1 suppression decisions. Only a `CiRecheck` candidate evaluated while the
/// opt-in flag is on carries a decision; other edges and flag-off runs keep the Slice A record
/// shape unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::crew) enum WakeSuppressionDecision {
    Suppressed,
    NotSuppressed,
}
impl WakeSuppressionDecision {
    pub(in crate::crew) fn code(self) -> &'static str {
        match self {
            Self::Suppressed => "suppressed",
            Self::NotSuppressed => "not_suppressed",
        }
    }
}
/// Closed Order 4 F1 suppression reasons. No raw ids, errors, prompts or paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::crew) enum WakeSuppressionReason {
    Changed,
    BaselineMissing,
    StateUnreadable,
    TriggerMissing,
    ProtectedEdge,
    NoUsefulWork,
    TerminalRecheck,
    BudgetAtCap,
    AuthorityChanged,
    PermissionChanged,
    ApprovalChanged,
    LeaseExpiredOrUnknown,
    GuidanceChanged,
    QueueFailure,
    RecheckRescheduleFailed,
    RedundantUnchanged,
}
impl WakeSuppressionReason {
    pub(in crate::crew) fn code(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::BaselineMissing => "baseline_missing",
            Self::StateUnreadable => "state_unreadable",
            Self::TriggerMissing => "trigger_missing",
            Self::ProtectedEdge => "protected_edge",
            Self::NoUsefulWork => "no_useful_work",
            Self::TerminalRecheck => "terminal_recheck",
            Self::BudgetAtCap => "budget_at_cap",
            Self::AuthorityChanged => "authority_changed",
            Self::PermissionChanged => "permission_changed",
            Self::ApprovalChanged => "approval_changed",
            Self::LeaseExpiredOrUnknown => "lease_expired_or_unknown",
            Self::GuidanceChanged => "guidance_changed",
            Self::QueueFailure => "queue_failure",
            Self::RecheckRescheduleFailed => "recheck_reschedule_failed",
            Self::RedundantUnchanged => "redundant_unchanged",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SuppressionRecord {
    decision: WakeSuppressionDecision,
    reason: WakeSuppressionReason,
}

/// Closed set of automatic and protected wake edges. Protected edges are observed only and can
/// never be suppression candidates.
#[derive(Clone, Debug)]
pub(in crate::crew) enum WakeEdge {
    IdleGoal,
    CiRecheck,
    ReviewNotice {
        subject: String,
        notice: String,
    },
    CounterexampleEscalation {
        finding: String,
        attempts: u32,
    },
    FormalResult {
        task: String,
        result: String,
        state: String,
        final_result: bool,
        held: bool,
    },
    BatchSettlement {
        batch_run_id: String,
        outcomes: Vec<(String, String)>,
    },
    EarlyGoalRelease {
        batch_run_id: String,
        outcomes: Vec<(String, String)>,
    },
    HumanResume {
        goal: String,
    },
    PersonRetry {
        task: String,
    },
}
impl WakeEdge {
    pub(in crate::crew) fn code(&self) -> &'static str {
        match self {
            Self::IdleGoal => "idle_goal",
            Self::CiRecheck => "ci_recheck",
            Self::ReviewNotice { .. } => "review_notice",
            Self::CounterexampleEscalation { .. } => "counterexample_escalation",
            Self::FormalResult { .. } => "formal_result",
            Self::BatchSettlement { .. } => "batch_settlement",
            Self::EarlyGoalRelease { .. } => "early_goal_release",
            Self::HumanResume { .. } => "human_resume",
            Self::PersonRetry { .. } => "person_retry",
        }
    }
    pub(in crate::crew) fn is_protected(&self) -> bool {
        matches!(self, Self::HumanResume { .. } | Self::PersonRetry { .. })
    }
    fn outcome_counts(&self) -> OutcomeCounts {
        let outcomes: &[(String, String)] = match self {
            Self::BatchSettlement { outcomes, .. } | Self::EarlyGoalRelease { outcomes, .. } => {
                outcomes
            }
            _ => return OutcomeCounts::default(),
        };
        let mut counts = OutcomeCounts::default();
        for (_, status) in outcomes {
            let bump = match status.as_str() {
                "Done" => &mut counts.done,
                "Failed" => &mut counts.failed,
                "Stopped" => &mut counts.stopped,
                _ => &mut counts.other,
            };
            *bump = bump.saturating_add(1);
            counts.total = counts.total.saturating_add(1);
        }
        counts
    }
}
/// Bounded outcome counts for batch edges; all zero for non-batch edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OutcomeCounts {
    pub done: u16,
    pub failed: u16,
    pub stopped: u16,
    pub other: u16,
    pub total: u16,
}
/// The compared plan fields. A change in any field is recorded by its closed code.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::crew) enum WakeObservedField {
    GoalRevision,
    ActiveWork,
    Readiness,
    DependencyEvidence,
    Approvals,
    Leases,
    PermissionMode,
    Budget,
    Guidance,
    DeliveredResults,
}
impl WakeObservedField {
    pub(in crate::crew) const ALL: [Self; 10] = [
        Self::GoalRevision,
        Self::ActiveWork,
        Self::Readiness,
        Self::DependencyEvidence,
        Self::Approvals,
        Self::Leases,
        Self::PermissionMode,
        Self::Budget,
        Self::Guidance,
        Self::DeliveredResults,
    ];
    pub(in crate::crew) fn code(self) -> &'static str {
        match self {
            Self::GoalRevision => "goal_revision",
            Self::ActiveWork => "active_work",
            Self::Readiness => "readiness",
            Self::DependencyEvidence => "dependency_evidence",
            Self::Approvals => "approvals",
            Self::Leases => "leases",
            Self::PermissionMode => "permission_mode",
            Self::Budget => "budget",
            Self::Guidance => "guidance",
            Self::DeliveredResults => "delivered_results",
        }
    }
    pub(in crate::crew) fn index(self) -> usize {
        self as usize
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetRole {
    Lead,
    TaskLead,
}
impl TargetRole {
    fn code(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::TaskLead => "task_lead",
        }
    }
}
/// Why a candidate was classified as it was. `redundant_candidate` is the only class counted as
/// a redundancy candidate; it is never a suppression in this slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WakeObservationClass {
    Changed,
    RedundantCandidate,
    UnchangedIdle,
    BaselineUnknown,
    Protected,
    Unavailable,
}
impl WakeObservationClass {
    fn code(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::RedundantCandidate => "redundant_candidate",
            Self::UnchangedIdle => "unchanged_idle",
            Self::BaselineUnknown => "baseline_unknown",
            Self::Protected => "protected",
            Self::Unavailable => "unavailable",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WakeCondition {
    EdgeProtected,
    BaselineMissing,
    WorkIdle,
    StateUnreadable,
    TriggerMissing,
}
impl WakeCondition {
    fn code(self) -> &'static str {
        match self {
            Self::EdgeProtected => "edge_protected",
            Self::BaselineMissing => "baseline_missing",
            Self::WorkIdle => "work_idle",
            Self::StateUnreadable => "state_unreadable",
            Self::TriggerMissing => "trigger_missing",
        }
    }
}
/// Recorded observation view: closed codes and bounded counts only. No ids, prompts, payloads,
/// paths, hashes, secrets or free-form errors ever appear here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordedWakeObservation {
    pub schema: u8,
    pub seq: u64,
    pub edge: &'static str,
    pub class: &'static str,
    pub changed: Vec<&'static str>,
    pub condition: Option<&'static str>,
    pub target_role: &'static str,
    pub work_active: bool,
    pub enqueued: bool,
    /// `None` for flag-off runs and non-CI edges (Slice A shape); `Some` only for an evaluated
    /// `CiRecheck` when F1 is on. A suppressed skip is not an `enqueue_failed`.
    pub suppression_decision: Option<&'static str>,
    pub suppression_reason: Option<&'static str>,
    pub outcomes: OutcomeCounts,
}
/// Per-project cumulative counters. `saved_chief_calls_observed` stays zero in Slice A: no enqueue
/// is ever skipped. `redundant_candidates` is reported separately as a counterfactual signal only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectCounters {
    pub automatic_candidates: u64,
    pub protected_candidates: u64,
    pub changed_candidates: u64,
    pub redundant_candidates: u64,
    pub unchanged_idle_candidates: u64,
    pub baseline_unknown_candidates: u64,
    pub unavailable_candidates: u64,
    pub automatic_enqueued: u64,
    pub protected_enqueued: u64,
    pub enqueue_failed: u64,
    /// Actual CI-recheck skips (no wake, no reserve, cadence advanced, baseline unchanged).
    pub suppressed_candidates: u64,
    pub suppressed_ci_rechecks: u64,
    /// Closed per-reason counts (both suppressed and not_suppressed decisions).
    pub suppression_reasons: BTreeMap<&'static str, u64>,
    pub saved_chief_calls_observed: u64,
    last_seq: u64,
}
#[cfg(any(test, feature = "test-support"))]
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WakeObservationSnapshot {
    pub counters: ProjectCounters,
    pub records: Vec<RecordedWakeObservation>,
    pub baselines: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct PlanFingerprint {
    fields: [String; 10],
}
impl Default for PlanFingerprint {
    fn default() -> Self {
        Self {
            fields: std::array::from_fn(|_| String::new()),
        }
    }
}
impl PlanFingerprint {
    fn set(&mut self, field: WakeObservedField, digest: String) {
        self.fields[field.index()] = digest;
    }
    fn get(&self, field: WakeObservedField) -> &str {
        &self.fields[field.index()]
    }
}
struct BaselineEntry {
    fingerprint: PlanFingerprint,
    last_seq: u64,
}
/// Stored observation for the test-only project-scoped snapshot accessor.
#[allow(dead_code)]
struct ObservationEntry {
    project_id: String,
    recorded: RecordedWakeObservation,
}
#[derive(Default)]
struct WakeObservationState {
    seq: u64,
    baselines: HashMap<(String, String), BaselineEntry>,
    counters: HashMap<String, ProjectCounters>,
    records: VecDeque<ObservationEntry>,
    guidance: HashMap<String, u64>,
}
/// In-memory observation state owned by `CrewRuntime`. Not persisted; resets on restart.
pub(crate) struct WakeObservation {
    state: Mutex<WakeObservationState>,
    enabled: AtomicBool,
    /// Test-only override for the opt-in F1 flag; production reads CoreConfig.
    suppression_enabled: AtomicBool,
}
impl Default for WakeObservation {
    fn default() -> Self {
        Self {
            state: Mutex::new(WakeObservationState::default()),
            enabled: AtomicBool::new(true),
            suppression_enabled: AtomicBool::new(false),
        }
    }
}
impl WakeObservation {
    fn lock_state(&self) -> std::sync::MutexGuard<'_, WakeObservationState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
/// A candidate snapshot returned by the pre-enqueue probe and committed after the enqueue call.
/// `inner == None` means disabled or unreadable target; the enqueue proceeds unchanged.
pub(crate) struct PendingWakeObservation {
    inner: Option<PendingInner>,
}
struct PendingInner {
    key: (String, String),
    role: TargetRole,
    edge: &'static str,
    class: WakeObservationClass,
    condition: Option<WakeCondition>,
    changed: Vec<WakeObservedField>,
    work_active: bool,
    outcomes: OutcomeCounts,
    fingerprint: Option<PlanFingerprint>,
    suppression: Option<SuppressionRecord>,
    attempted: bool,
}
impl PendingWakeObservation {
    fn disabled() -> Self {
        Self { inner: None }
    }
    fn new(inner: PendingInner) -> Self {
        Self { inner: Some(inner) }
    }
    /// True when observation is disabled or the target could not be attributed; the caller then
    /// keeps the exact existing wake path and records nothing for suppression.
    pub(in crate::crew) fn is_disabled(&self) -> bool {
        self.inner.is_none()
    }
    pub(in crate::crew) fn set_suppression(
        &mut self,
        decision: WakeSuppressionDecision,
        reason: WakeSuppressionReason,
    ) {
        if let Some(inner) = self.inner.as_mut() {
            inner.suppression = Some(SuppressionRecord { decision, reason });
        }
    }
    pub(in crate::crew) fn mark_not_attempted(&mut self) {
        if let Some(inner) = self.inner.as_mut() {
            inner.attempted = false;
        }
    }
}
struct Gathered {
    fingerprint: PlanFingerprint,
    work_active: bool,
}

fn unavailable_pending(
    key: (String, String),
    role: TargetRole,
    edge: &'static str,
    outcomes: OutcomeCounts,
    condition: WakeCondition,
) -> PendingWakeObservation {
    PendingWakeObservation::new(PendingInner {
        key,
        role,
        edge,
        class: WakeObservationClass::Unavailable,
        condition: Some(condition),
        changed: Vec::new(),
        work_active: false,
        outcomes,
        fingerprint: None,
        suppression: None,
        attempted: true,
    })
}
/// Builds the batch/early-release edge from the coordinator's ready wake token without
/// changing the token or the prompt.
pub(in crate::crew) fn edge_for_ready_wake(ready: &ReadyWake) -> WakeEdge {
    let outcomes: Vec<(String, String)> = ready
        .outcomes()
        .iter()
        .map(|outcome| (outcome.task_id.clone(), outcome.status.clone()))
        .collect();
    let batch_run_id = ready.batch_run_id().to_owned();
    if ready.partial {
        WakeEdge::EarlyGoalRelease {
            batch_run_id,
            outcomes,
        }
    } else {
        WakeEdge::BatchSettlement {
            batch_run_id,
            outcomes,
        }
    }
}
#[cfg(test)]
mod tests;
