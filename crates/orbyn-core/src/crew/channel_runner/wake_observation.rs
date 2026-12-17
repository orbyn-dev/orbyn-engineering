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
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_contracts::{CrewGoal, CrewGoalAttempt, Thread};
use serde_json::{Value, json};

use super::goals::delivery_wait::pending;
use crate::app::Core;
use crate::crew::channel_wake::{ReadyWake, step_readiness};
use crate::crew::profile::ProjectCrewStore;
use crate::util::sha256_hex;
const OBSERVATION_SCHEMA: u8 = 1;
const MAX_TARGET_BASELINES: usize = 256;
const MAX_PROJECT_COUNTERS: usize = 64;
const MAX_OBSERVATION_RECORDS: usize = 512;
const MAX_GUIDANCE_TARGETS: usize = 1024;
const MAX_ACTIVE_ENTRIES: usize = 64;
const MAX_APPROVAL_ROWS: usize = 200;
const MAX_APPROVAL_THREADS: usize = 66;
const MAX_LEASE_ROWS: usize = 128;
const MAX_TRIGGER_BYTES: usize = 32_768;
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
        final_result: bool,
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
}
impl Default for WakeObservation {
    fn default() -> Self {
        Self {
            state: Mutex::new(WakeObservationState::default()),
            enabled: AtomicBool::new(true),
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
}
impl PendingWakeObservation {
    fn disabled() -> Self {
        Self { inner: None }
    }
    fn new(inner: PendingInner) -> Self {
        Self { inner: Some(inner) }
    }
}
struct Gathered {
    fingerprint: PlanFingerprint,
    work_active: bool,
}
fn digest(parts: &[String]) -> String {
    let mut buf = Vec::new();
    for part in parts {
        buf.extend_from_slice(part.len().to_string().as_bytes());
        buf.push(b':');
        buf.extend_from_slice(part.as_bytes());
        buf.push(b';');
    }
    sha256_hex(&buf)
}
fn digest_json(value: &Value) -> Option<String> {
    serde_json::to_string(value)
        .ok()
        .map(|text| digest(&[text]))
}
fn sorted_json_markers(mut markers: Vec<String>) -> Vec<String> {
    markers.sort();
    markers
}
fn trigger_parts(edge: &WakeEdge, goal: Option<&CrewGoal>) -> Option<Vec<String>> {
    let mut parts = vec![edge.code().to_owned()];
    match edge {
        WakeEdge::BatchSettlement {
            batch_run_id,
            outcomes,
        }
        | WakeEdge::EarlyGoalRelease {
            batch_run_id,
            outcomes,
        } => {
            if batch_run_id.is_empty() {
                return None;
            }
            parts.push(batch_run_id.clone());
            let mut keys: Vec<&(String, String)> = outcomes.iter().collect();
            keys.sort();
            for (task, status) in keys {
                parts.push(task.clone());
                parts.push(status.clone());
            }
        }
        WakeEdge::IdleGoal => {
            let goal = goal?;
            if goal.id.is_empty() {
                return None;
            }
            parts.push(goal.id.clone());
            parts.push(goal.state.clone());
            parts.push(goal.attempts.len().to_string());
            for attempt in &goal.attempts {
                parts.push(attempt.task_id.clone());
                parts.push(attempt.step_id.clone());
                parts.push(attempt.state.clone());
                parts.push(attempt.superseded_at.is_some().to_string());
            }
        }
        WakeEdge::CiRecheck => {
            let goal = goal?;
            let (task, prior) = pending(goal)?;
            parts.push(goal.id.clone());
            parts.push(task.to_owned());
            parts.push(prior.to_owned());
            parts.push(goal.attempts.len().to_string());
        }
        WakeEdge::ReviewNotice { subject, notice } => {
            if subject.is_empty() || notice.is_empty() {
                return None;
            }
            parts.push(subject.clone());
            parts.push(notice.clone());
        }
        WakeEdge::CounterexampleEscalation { finding, attempts } => {
            if finding.is_empty() {
                return None;
            }
            parts.push(finding.clone());
            parts.push(attempts.to_string());
        }
        WakeEdge::FormalResult {
            task,
            result,
            final_result,
        } => {
            if task.is_empty() || result.is_empty() {
                return None;
            }
            parts.push(task.clone());
            parts.push(result.clone());
            parts.push(final_result.to_string());
        }
        WakeEdge::HumanResume { goal } | WakeEdge::PersonRetry { task: goal } => {
            parts.push(goal.clone());
        }
    }
    if parts.iter().map(String::len).sum::<usize>() > MAX_TRIGGER_BYTES {
        return None;
    }
    Some(parts)
}
fn attempt_value(attempt: &CrewGoalAttempt) -> Value {
    json!({
        "step": &attempt.step_id,
        "task": &attempt.task_id,
        "bot": &attempt.bot_id,
        "state": &attempt.state,
        "superseded": attempt.superseded_at.is_some(),
        "writer_head": &attempt.writer_head,
        "evidence": attempt.evidence.as_deref().is_some_and(|text| !text.trim().is_empty()),
    })
}
fn goal_revision_digest(goal: Option<&CrewGoal>) -> Option<String> {
    let Some(goal) = goal else {
        return Some(digest(&["no_goal".to_owned()]));
    };
    let plan = serde_json::to_value(&goal.plan).ok()?;
    let attempts: Vec<Value> = goal.attempts.iter().map(attempt_value).collect();
    let value = json!({
        "id": goal.id,
        "state": goal.state,
        "baseline_head": goal.baseline_head,
        "origin": goal.origin,
        "checks": goal.checks,
        "plan": plan,
        "attempts": attempts,
    });
    digest_json(&value)
}
fn dependency_markers(goal: Option<&CrewGoal>) -> Option<Vec<String>> {
    let Some(goal) = goal else {
        return Some(Vec::new());
    };
    let mut deps: Vec<&str> = goal
        .plan
        .steps
        .iter()
        .flat_map(|step| step.depends_on.iter().map(String::as_str))
        .collect();
    deps.sort_unstable();
    deps.dedup();
    Some(
        deps.into_iter()
            .map(|dep| {
                let current: Vec<&CrewGoalAttempt> = goal
                    .attempts
                    .iter()
                    .filter(|attempt| attempt.step_id == dep && attempt.superseded_at.is_none())
                    .collect();
                let passed = current.iter().find(|attempt| attempt.state == "succeeded");
                format!(
                    "{}|{}|{}|{}|{}",
                    dep,
                    passed.is_some(),
                    goal.attempts.iter().any(|attempt| {
                        attempt.step_id == dep && attempt.superseded_at.is_some()
                    }),
                    passed.is_some_and(|attempt| {
                        attempt
                            .evidence
                            .as_deref()
                            .is_some_and(|text| !text.trim().is_empty())
                    }),
                    passed
                        .and_then(|attempt| attempt.writer_head.as_deref())
                        .unwrap_or(""),
                )
            })
            .collect(),
    )
}
fn readiness_markers(goal: Option<&CrewGoal>) -> Option<Vec<String>> {
    let Some(goal) = goal else {
        return Some(Vec::new());
    };
    Some(
        step_readiness(goal)
            .into_iter()
            .map(|step| {
                format!(
                    "{}|{}|{}|{}",
                    step.step_id, step.kind, step.ready, step.blocked_by
                )
            })
            .collect(),
    )
}
struct ActiveGather {
    markers: Vec<String>,
    child_threads: Vec<String>,
    turn_budgets: Vec<u32>,
    pending_batches: bool,
    live_goal_attempts: bool,
}
struct AuthorityGather {
    permission_digest: String,
    approvals_digest: String,
}
struct LeaseGather {
    digest: String,
}
struct BudgetGather {
    digest: String,
}
fn permission_name(thread: &Thread) -> String {
    thread
        .lifecycle
        .as_ref()
        .map(|lifecycle| format!("{:?}", lifecycle.permission_mode))
        .unwrap_or_else(|| "none".to_owned())
}
fn approval_state_name(state: &orbyn_contracts::ApprovalState) -> String {
    format!("{state:?}")
}
fn no_markers_digest(parts: &[String]) -> String {
    if parts.is_empty() {
        digest(&["none".to_owned()])
    } else {
        digest(parts)
    }
}
impl Core {
    /// Builds the observation for a protected edge and commits it after the enqueue call. The
    /// target thread is read only to attribute the record to its project; no plan reads happen.
    pub(in crate::crew) fn observe_wake_before(
        &self,
        target_thread_id: &str,
        edge: WakeEdge,
    ) -> PendingWakeObservation {
        let observation = &self.crew.wake_observation;
        if !observation.enabled.load(Ordering::Relaxed) {
            return PendingWakeObservation::disabled();
        }
        let Ok(thread) = self.store.thread(target_thread_id) else {
            return PendingWakeObservation::disabled();
        };
        let project_id = thread.project_id.clone();
        let role = if self.is_channel_bot_thread(target_thread_id) {
            TargetRole::TaskLead
        } else {
            TargetRole::Lead
        };
        let outcomes = edge.outcome_counts();
        if edge.is_protected() {
            return PendingWakeObservation::new(PendingInner {
                key: (project_id, target_thread_id.to_owned()),
                role,
                edge: edge.code(),
                class: WakeObservationClass::Protected,
                condition: Some(WakeCondition::EdgeProtected),
                changed: Vec::new(),
                work_active: false,
                outcomes,
                fingerprint: None,
            });
        }
        let goal = match self.store.crew_goal(target_thread_id) {
            Ok(goal) => goal,
            Err(_) => {
                return unavailable_pending(
                    (project_id, target_thread_id.to_owned()),
                    role,
                    edge.code(),
                    outcomes,
                    WakeCondition::StateUnreadable,
                );
            }
        };
        let Some(parts) = trigger_parts(&edge, goal.as_ref()) else {
            return unavailable_pending(
                (project_id, target_thread_id.to_owned()),
                role,
                edge.code(),
                outcomes,
                WakeCondition::TriggerMissing,
            );
        };
        let trigger = digest(&parts);
        let Some(gathered) =
            self.gather_plan_state(&thread, target_thread_id, role, goal.as_ref(), &trigger)
        else {
            return unavailable_pending(
                (project_id, target_thread_id.to_owned()),
                role,
                edge.code(),
                outcomes,
                WakeCondition::StateUnreadable,
            );
        };
        let mut fingerprint = gathered.fingerprint;
        let key = (project_id, target_thread_id.to_owned());
        let (class, condition, changed) = {
            let state = observation.lock_state();
            let epoch = state.guidance.get(target_thread_id).copied().unwrap_or(0);
            fingerprint.set(
                WakeObservedField::Guidance,
                digest(&[format!("guidance:{epoch}"), role.code().to_owned()]),
            );
            match state.baselines.get(&key) {
                None => (
                    WakeObservationClass::BaselineUnknown,
                    Some(WakeCondition::BaselineMissing),
                    Vec::new(),
                ),
                Some(baseline) => {
                    let changed: Vec<WakeObservedField> = WakeObservedField::ALL
                        .iter()
                        .copied()
                        .filter(|field| baseline.fingerprint.get(*field) != fingerprint.get(*field))
                        .collect();
                    if changed.is_empty() {
                        if gathered.work_active {
                            (WakeObservationClass::RedundantCandidate, None, changed)
                        } else {
                            (
                                WakeObservationClass::UnchangedIdle,
                                Some(WakeCondition::WorkIdle),
                                changed,
                            )
                        }
                    } else {
                        (WakeObservationClass::Changed, None, changed)
                    }
                }
            }
        };
        PendingWakeObservation::new(PendingInner {
            key,
            role,
            edge: edge.code(),
            class,
            condition,
            changed,
            work_active: gathered.work_active,
            outcomes,
            fingerprint: Some(fingerprint),
        })
    }
    fn gather_plan_state(
        &self,
        thread: &Thread,
        target_thread_id: &str,
        role: TargetRole,
        goal: Option<&CrewGoal>,
        trigger: &str,
    ) -> Option<Gathered> {
        let goal_revision = goal_revision_digest(goal)?;
        let active = self.gather_active(target_thread_id, goal)?;
        let readiness = readiness_markers(goal)?;
        let dependency = dependency_markers(goal)?;
        let authority =
            self.gather_authority(thread, target_thread_id, role, &active.child_threads)?;
        let leases = self.gather_leases(goal, &active.markers)?;
        let budget = self.gather_budget(thread.project_id.as_str(), &active.turn_budgets)?;
        let delivered = digest(&[trigger.to_owned()]);
        let mut fingerprint = PlanFingerprint::default();
        fingerprint.set(WakeObservedField::GoalRevision, goal_revision);
        fingerprint.set(
            WakeObservedField::ActiveWork,
            no_markers_digest(&active.markers),
        );
        fingerprint.set(WakeObservedField::Readiness, no_markers_digest(&readiness));
        fingerprint.set(
            WakeObservedField::DependencyEvidence,
            no_markers_digest(&dependency),
        );
        fingerprint.set(WakeObservedField::Approvals, authority.approvals_digest);
        fingerprint.set(WakeObservedField::Leases, leases.digest);
        fingerprint.set(
            WakeObservedField::PermissionMode,
            authority.permission_digest,
        );
        fingerprint.set(WakeObservedField::Budget, budget.digest);
        fingerprint.set(WakeObservedField::DeliveredResults, delivered);
        let work_active =
            !active.markers.is_empty() || active.pending_batches || active.live_goal_attempts;
        Some(Gathered {
            fingerprint,
            work_active,
        })
    }
    fn gather_active(
        &self,
        target_thread_id: &str,
        goal: Option<&CrewGoal>,
    ) -> Option<ActiveGather> {
        struct EntryCopy {
            child_id: String,
            parent: String,
            bot_id: String,
            task_id: String,
            depth: u8,
            origin: String,
            batch_run_id: Option<String>,
            caller_thread_id: Option<String>,
            waiting_approval: bool,
            turn_budget: u32,
            owned_paths: Vec<String>,
            worktree_present: bool,
        }
        let (entries, pending_batches) = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut entries = Vec::new();
            for (child_id, entry) in &reg.active_by_child {
                if entry.parent_thread_id != target_thread_id
                    && entry.caller_thread_id.as_deref() != Some(target_thread_id)
                {
                    continue;
                }
                entries.push(EntryCopy {
                    child_id: child_id.clone(),
                    parent: entry.parent_thread_id.clone(),
                    bot_id: entry.bot_id.clone(),
                    task_id: entry.task_id.clone(),
                    depth: entry.depth,
                    origin: format!("{:?}", entry.origin),
                    batch_run_id: entry.batch_run_id.clone(),
                    caller_thread_id: entry.caller_thread_id.clone(),
                    waiting_approval: entry.waiting_approval,
                    turn_budget: entry.turn_budget,
                    owned_paths: entry.owned_paths.clone(),
                    worktree_present: entry.worktree.is_some(),
                });
            }
            if entries.len() > MAX_ACTIVE_ENTRIES {
                return None;
            }
            let pending_batches = reg.wake.has_pending_batches(target_thread_id);
            (entries, pending_batches)
        };
        let mut markers = Vec::new();
        let mut child_threads = Vec::new();
        let mut turn_budgets = Vec::new();
        for entry in entries {
            let snapshot = self.crew.bot_drain.snapshot(&entry.parent, &entry.bot_id);
            let mut owned = entry.owned_paths.clone();
            owned.sort();
            let drain_state = snapshot.as_ref().map(|snap| format!("{:?}", snap.state));
            let marker = serde_json::to_string(&json!({
                "child": &entry.child_id,
                "bot": &entry.bot_id,
                "task": &entry.task_id,
                "depth": entry.depth,
                "origin": &entry.origin,
                "batch": &entry.batch_run_id,
                "caller": &entry.caller_thread_id,
                "waiting_approval": entry.waiting_approval,
                "turn_budget": entry.turn_budget,
                "owned_paths": &owned,
                "worktree": entry.worktree_present,
                "drain_state": &drain_state,
            }))
            .ok()?;
            markers.push(marker);
            child_threads.push(entry.child_id);
            turn_budgets.push(entry.turn_budget);
        }
        let mut live_goal_attempts = Vec::new();
        if let Some(goal) = goal {
            for attempt in &goal.attempts {
                if attempt.superseded_at.is_none()
                    && matches!(attempt.state.as_str(), "queued" | "running")
                {
                    live_goal_attempts.push(
                        serde_json::to_string(&json!({
                            "task": &attempt.task_id,
                            "step": &attempt.step_id,
                            "bot": &attempt.bot_id,
                            "state": &attempt.state,
                        }))
                        .ok()?,
                    );
                }
            }
        }
        let live = !live_goal_attempts.is_empty();
        let mut all = markers;
        all.extend(live_goal_attempts);
        child_threads.sort();
        child_threads.dedup();
        turn_budgets.sort_unstable();
        Some(ActiveGather {
            markers: sorted_json_markers(all),
            child_threads,
            turn_budgets,
            pending_batches,
            live_goal_attempts: live,
        })
    }
    fn gather_authority(
        &self,
        thread: &Thread,
        target_thread_id: &str,
        role: TargetRole,
        child_threads: &[String],
    ) -> Option<AuthorityGather> {
        let mut threads: Vec<String> = Vec::with_capacity(child_threads.len() + 1);
        threads.push(target_thread_id.to_owned());
        threads.extend(child_threads.iter().cloned());
        threads.sort();
        threads.dedup();
        if threads.len() > MAX_APPROVAL_THREADS {
            return None;
        }
        let project = self.store.project(&thread.project_id).ok()?;
        let mut target_permission = String::new();
        let mut child_permissions = Vec::new();
        let mut approval_markers = Vec::new();
        for thread_id in &threads {
            let current = self.store.thread(thread_id).ok()?;
            if thread_id == target_thread_id {
                target_permission = permission_name(&current);
            } else {
                child_permissions.push(format!("{thread_id}|{}", permission_name(&current)));
            }
            let approvals = self.store.approvals_for_thread(thread_id).ok()?;
            if approvals.len() >= MAX_APPROVAL_ROWS {
                return None;
            }
            let team_role = if thread_id == target_thread_id {
                "lead"
            } else {
                "child"
            };
            for approval in approvals {
                approval_markers.push(format!(
                    "{team_role}|{thread_id}|{}|{}",
                    approval.id,
                    approval_state_name(&approval.state)
                ));
            }
        }
        let autopilot = match role {
            TargetRole::Lead => format!(
                "{:?}",
                self.crew_autopilot_mode(&thread.project_id, target_thread_id)
            ),
            TargetRole::TaskLead => "task_lead".to_owned(),
        };
        let permission_digest = digest(&[
            target_permission,
            sorted_json_markers(child_permissions).join(","),
            project.trusted.to_string(),
            autopilot,
        ]);
        let approvals_digest = no_markers_digest(&sorted_json_markers(approval_markers));
        Some(AuthorityGather {
            permission_digest,
            approvals_digest,
        })
    }
    fn gather_leases(
        &self,
        goal: Option<&CrewGoal>,
        channel_scope: &[String],
    ) -> Option<LeaseGather> {
        let mut markers: Vec<String> = channel_scope.to_vec();
        let mut count = 0usize;
        if let Some(goal) = goal {
            for attempt in &goal.attempts {
                if attempt.superseded_at.is_some()
                    || !matches!(attempt.state.as_str(), "queued" | "running")
                {
                    continue;
                }
                let leases = self.store.crew_leases(&attempt.task_id).ok()?;
                for lease in leases {
                    count += 1;
                    if count > MAX_LEASE_ROWS {
                        return None;
                    }
                    let mut value = serde_json::to_value(&lease).ok()?;
                    if let Some(object) = value.as_object_mut() {
                        for key in [
                            "v",
                            "id",
                            "crew_id",
                            "author",
                            "created_at",
                            "expires_at",
                            "run_id",
                        ] {
                            object.remove(key);
                        }
                    }
                    markers.push(format!(
                        "{}|{}",
                        attempt.task_id,
                        serde_json::to_string(&value).ok()?
                    ));
                }
            }
        }
        Some(LeaseGather {
            digest: no_markers_digest(&sorted_json_markers(markers)),
        })
    }
    fn gather_budget(&self, project_id: &str, turn_budgets: &[u32]) -> Option<BudgetGather> {
        let profile = ProjectCrewStore::new(self.store.clone())
            .profile(project_id)
            .ok()?;
        let cap = self.max_consecutive_wakes_for_project(project_id);
        let budgets: Vec<String> = turn_budgets.iter().map(u32::to_string).collect();
        Some(BudgetGather {
            digest: digest(&[
                cap.to_string(),
                profile.turn_budget.to_string(),
                budgets.join(","),
            ]),
        })
    }
    /// Commits the observation after the existing enqueue call. Never changes control flow:
    /// baseline advances only after a successful automatic enqueue; protected edges clear it.
    pub(in crate::crew) fn commit_wake_observation(
        &self,
        pending: PendingWakeObservation,
        enqueued: bool,
    ) {
        let Some(inner) = pending.inner else {
            return;
        };
        let observation = &self.crew.wake_observation;
        let record = {
            let mut state = observation.lock_state();
            state.seq = state.seq.saturating_add(1);
            let seq = state.seq;
            let recorded = RecordedWakeObservation {
                schema: OBSERVATION_SCHEMA,
                seq,
                edge: inner.edge,
                class: inner.class.code(),
                changed: inner.changed.iter().map(|field| field.code()).collect(),
                condition: inner.condition.map(WakeCondition::code),
                target_role: inner.role.code(),
                work_active: inner.work_active,
                enqueued,
                outcomes: inner.outcomes,
            };
            if !state.counters.contains_key(&inner.key.0)
                && state.counters.len() >= MAX_PROJECT_COUNTERS
                && let Some(oldest) = state
                    .counters
                    .iter()
                    .min_by(|left, right| {
                        left.1
                            .last_seq
                            .cmp(&right.1.last_seq)
                            .then_with(|| left.0.cmp(right.0))
                    })
                    .map(|(project, _)| project.clone())
            {
                state.counters.remove(&oldest);
            }
            let counters = state.counters.entry(inner.key.0.clone()).or_default();
            counters.last_seq = seq;
            if inner.class == WakeObservationClass::Protected {
                counters.protected_candidates = counters.protected_candidates.saturating_add(1);
                if enqueued {
                    counters.protected_enqueued = counters.protected_enqueued.saturating_add(1);
                }
            } else {
                counters.automatic_candidates = counters.automatic_candidates.saturating_add(1);
                if enqueued {
                    counters.automatic_enqueued = counters.automatic_enqueued.saturating_add(1);
                } else {
                    counters.enqueue_failed = counters.enqueue_failed.saturating_add(1);
                }
                match inner.class {
                    WakeObservationClass::Changed => {
                        counters.changed_candidates = counters.changed_candidates.saturating_add(1);
                    }
                    WakeObservationClass::RedundantCandidate => {
                        counters.redundant_candidates =
                            counters.redundant_candidates.saturating_add(1);
                    }
                    WakeObservationClass::UnchangedIdle => {
                        counters.unchanged_idle_candidates =
                            counters.unchanged_idle_candidates.saturating_add(1);
                    }
                    WakeObservationClass::BaselineUnknown => {
                        counters.baseline_unknown_candidates =
                            counters.baseline_unknown_candidates.saturating_add(1);
                    }
                    WakeObservationClass::Unavailable => {
                        counters.unavailable_candidates =
                            counters.unavailable_candidates.saturating_add(1);
                    }
                    WakeObservationClass::Protected => {}
                }
            }
            if inner.class == WakeObservationClass::Protected {
                state.baselines.remove(&inner.key);
            } else if enqueued && let Some(fingerprint) = inner.fingerprint.clone() {
                if !state.baselines.contains_key(&inner.key)
                    && state.baselines.len() >= MAX_TARGET_BASELINES
                    && let Some(oldest) = state
                        .baselines
                        .iter()
                        .min_by(|left, right| {
                            left.1
                                .last_seq
                                .cmp(&right.1.last_seq)
                                .then_with(|| left.0.cmp(right.0))
                        })
                        .map(|(key, _)| key.clone())
                {
                    state.baselines.remove(&oldest);
                }
                state.baselines.insert(
                    inner.key.clone(),
                    BaselineEntry {
                        fingerprint,
                        last_seq: seq,
                    },
                );
            }
            state.records.push_back(ObservationEntry {
                project_id: inner.key.0.clone(),
                recorded: recorded.clone(),
            });
            while state.records.len() > MAX_OBSERVATION_RECORDS {
                state.records.pop_front();
            }
            recorded
        };
        tracing::info!(
            target: "crew::wake_observe",
            schema = record.schema,
            seq = record.seq,
            edge = record.edge,
            class = record.class,
            changed = %record.changed.join(","),
            condition = record.condition.unwrap_or(""),
            target_role = record.target_role,
            work_active = record.work_active,
            enqueued = record.enqueued,
            done = record.outcomes.done,
            failed = record.outcomes.failed,
            stopped = record.outcomes.stopped,
            other = record.outcomes.other,
            total = record.outcomes.total,
            "chief wake observation"
        );
    }
    /// Bumps the in-memory human-guidance epoch for a thread. Called only from
    /// `note_crew_human_message`; never persists and never changes wake state.
    pub(in crate::crew) fn note_wake_guidance(&self, thread_id: &str) {
        let observation = &self.crew.wake_observation;
        let mut state = observation.lock_state();
        if !state.guidance.contains_key(thread_id) && state.guidance.len() >= MAX_GUIDANCE_TARGETS {
            let removable = state
                .guidance
                .keys()
                .find(|key| !state.baselines.keys().any(|(_, thread)| thread == *key))
                .cloned();
            if let Some(key) = removable {
                state.guidance.remove(&key);
            } else if let Some(key) = state.guidance.keys().next().cloned() {
                state.guidance.remove(&key);
            }
        }
        let epoch = state.guidance.entry(thread_id.to_owned()).or_insert(0);
        *epoch = epoch.saturating_add(1);
    }
    /// Invalidates in-memory baselines for a stopped/cleared thread and its nested helper children.
    /// Called from the existing wake-clear and stop-all/archive paths.
    pub(in crate::crew) fn invalidate_wake_baselines(&self, thread_id: &str, children: &[String]) {
        let observation = &self.crew.wake_observation;
        let mut state = observation.lock_state();
        state.baselines.retain(|(_, thread), _| {
            thread != thread_id && !children.iter().any(|child| child == thread)
        });
    }
    /// Test-only switch so the same fixture can run with observation enabled and disabled.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn set_wake_observation_enabled(&self, enabled: bool) {
        self.crew
            .wake_observation
            .enabled
            .store(enabled, Ordering::Relaxed);
    }
    /// Test-only project-scoped snapshot: counters, recorded views and baseline count only.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn wake_observation_snapshot(&self, project_id: &str) -> WakeObservationSnapshot {
        let state = self.crew.wake_observation.lock_state();
        WakeObservationSnapshot {
            counters: state.counters.get(project_id).cloned().unwrap_or_default(),
            records: state
                .records
                .iter()
                .filter(|entry| entry.project_id == project_id)
                .map(|entry| entry.recorded.clone())
                .collect(),
            baselines: state
                .baselines
                .keys()
                .filter(|(project, _)| project == project_id)
                .count(),
        }
    }
    /// Test-only total baseline count for cap/eviction assertions.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn wake_observation_baseline_count(&self) -> usize {
        self.crew.wake_observation.lock_state().baselines.len()
    }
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
