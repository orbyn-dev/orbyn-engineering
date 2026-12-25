use orbyn_contracts::{CrewGoal, CrewGoalAttempt, Thread};
use serde_json::{Value, json};

use super::*;
use crate::app::Core;
use crate::crew::channel_runner::goals::delivery_wait::pending;
use crate::crew::channel_wake::step_readiness;
use crate::crew::profile::ProjectCrewStore;
use crate::util::sha256_hex;

pub(super) fn digest(parts: &[String]) -> String {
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
/// Candidate trigger identity for `delivered_results`: batch outcomes, pending CI, review notice key,
/// formal result id/state/held-message presence, counterexample, idle and protected identity. Goal
/// attempt terminal states are compared by `goal_revision`; texts and timestamps never enter.
pub(super) fn trigger_parts(edge: &WakeEdge, goal: Option<&CrewGoal>) -> Option<Vec<String>> {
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
            state,
            final_result,
            held,
        } => {
            if task.is_empty() || result.is_empty() || state.is_empty() {
                return None;
            }
            parts.push(task.clone());
            parts.push(result.clone());
            parts.push(state.clone());
            parts.push(final_result.to_string());
            parts.push(held.to_string());
        }
        WakeEdge::HumanResume { goal } | WakeEdge::PersonRetry { task: goal } => {
            parts.push(goal.clone());
        }
    }
    if parts.len() > MAX_TRIGGER_PARTS
        || parts.iter().map(String::len).sum::<usize>() > MAX_TRIGGER_BYTES
    {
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
pub(super) fn goal_revision_digest(goal: Option<&CrewGoal>) -> Option<String> {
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
pub(super) fn dependency_markers(goal: Option<&CrewGoal>) -> Option<Vec<String>> {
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
    channel_scope: Vec<String>,
    child_threads: Vec<String>,
    turn_budgets: Vec<u32>,
    pending_batches: bool,
    live_goal_attempts: bool,
}
pub(super) struct AuthorityGather {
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
    pub(super) fn gather_plan_state(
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
        let leases = self.gather_leases(goal, &active.channel_scope)?;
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
        let mut channel_scope = Vec::new();
        let mut child_threads = Vec::new();
        let mut turn_budgets = Vec::new();
        for entry in entries {
            let snapshot = self.crew.bot_drain.snapshot(&entry.parent, &entry.bot_id);
            let mut owned = entry.owned_paths.clone();
            if let Some(snap) = &snapshot {
                owned.extend(snap.owned_paths.iter().cloned());
            }
            owned.sort();
            owned.dedup();
            let worktree = entry.worktree_present
                || snapshot
                    .as_ref()
                    .is_some_and(|snap| snap.worktree_path.is_some());
            let is_writer = snapshot.as_ref().map(|snap| snap.is_writer);
            markers.push(
                serde_json::to_string(&json!({
                    "task": &entry.task_id,
                    "bot": &entry.bot_id,
                    "state": "active",
                    "origin": &entry.origin,
                    "batch": &entry.batch_run_id,
                    "depth": entry.depth,
                }))
                .ok()?,
            );
            channel_scope.push(
                serde_json::to_string(&json!({
                    "task": &entry.task_id,
                    "owned_paths": &owned,
                    "worktree": worktree,
                    "is_writer": is_writer,
                }))
                .ok()?,
            );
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
                            "origin": "goal_attempt",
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
            channel_scope: sorted_json_markers(channel_scope),
            child_threads,
            turn_budgets,
            pending_batches,
            live_goal_attempts: live,
        })
    }
    pub(super) fn gather_authority(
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
            if approvals.len() >= MAX_APPROVAL_ROWS
                || approval_markers.len() + approvals.len() > MAX_APPROVAL_ROWS
            {
                return None;
            }
            let team_role = if thread_id == target_thread_id {
                "lead"
            } else {
                "child"
            };
            for approval in approvals {
                approval_markers.push(format!(
                    "{team_role}|{}|{}",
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
}
