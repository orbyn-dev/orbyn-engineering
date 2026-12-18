//! Pure, read-only classification of a Crew goal's next valid outcome (Order 4, Slice B).
//!
//! This module decides what an idle goal still needs: newly admitted ready work, a valid wait
//! with current prerequisites and a wake condition, completion, a human decision, or an explicit
//! blocker. It never writes, schedules, cancels, or fabricates a task, attempt or receipt.

use std::collections::BTreeSet;

use orbyn_contracts::{CrewGoal, CrewGoalAttempt, CrewGoalPlan, CrewGoalStep};
use orbyn_util::util::sha256_hex;

use super::{live, passed, plan, spent_budget};

/// Most step IDs shown in a closed blocker/reminder detail; the rest are counted only.
const MAX_BLOCKER_IDS: usize = 8;
/// Longest first evidence line that can influence the in-memory progress key.
const MAX_EVIDENCE_KEY_CHARS: usize = 200;

/// Why an active goal has no usable next outcome. Closed codes only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalBlockReason {
    /// A live attempt no longer has current prerequisites (or was superseded).
    StaleWait,
    /// No step is claimable and the plan is not all-passed (defensive; invalid plans are separate).
    NoReadyWork,
}

impl GoalBlockReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::StaleWait => "stale_wait",
            Self::NoReadyWork => "no_ready_work",
        }
    }
}

/// Closed classification of an idle/goal-advance state. No free-text codes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalAdvance {
    /// At least one step can be claimed now (a new step, a retry, or an allowed repair).
    Ready {
        steps: Vec<String>,
        failed: Vec<String>,
    },
    /// Every step has a current non-superseded pass; completion is still an explicit lead action.
    AwaitingCompletion,
    /// No live attempt and no claimable step, with the listed steps and recent failures.
    Blocked {
        reason: GoalBlockReason,
        steps: Vec<String>,
        failed: Vec<String>,
    },
    /// A current live worker attempt is a valid wait (its prerequisites are current).
    Waiting { steps: Vec<String> },
    /// A running Chief delivery attempt is waiting for CI; the caller validates its wake condition.
    DeliveryWaiting { step: String, task: String },
    /// Attempt budget is spent (or the goal is already exhausted).
    Exhausted { failed: Vec<String> },
    /// Stored plan topology is invalid (for example a circular or unknown dependency).
    InvalidPlan { code: &'static str },
    /// The goal is not active (paused, stopped, completed, planning or plan_failed).
    Inactive,
}

impl GoalAdvance {
    /// Closed top-level code, used in prompts, summaries and tests.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Ready { .. } => "ready",
            Self::AwaitingCompletion => "awaiting_completion",
            Self::Blocked { .. } => "blocked",
            Self::Waiting { .. } => "waiting",
            Self::DeliveryWaiting { .. } => "delivery_waiting",
            Self::Exhausted { .. } => "exhausted",
            Self::InvalidPlan { .. } => "invalid_plan",
            Self::Inactive => "inactive",
        }
    }

    /// Bounded closed detail string: codes, booleans and a few plan step IDs only.
    /// Never contains prompts, summaries, paths, errors or raw task IDs.
    pub fn detail(&self) -> String {
        match self {
            Self::Ready { steps, failed } => {
                with_failed(format!("advance=ready; ready={}", ids(steps)), failed)
            }
            Self::AwaitingCompletion => "advance=awaiting_completion".to_owned(),
            Self::Blocked {
                reason,
                steps,
                failed,
            } => with_failed(
                format!(
                    "advance=blocked; reason={}; steps={}",
                    reason.code(),
                    ids(steps)
                ),
                failed,
            ),
            Self::Waiting { steps } => format!("advance=waiting; steps={}", ids(steps)),
            Self::DeliveryWaiting { step, .. } => {
                format!("advance=delivery_waiting; step={step}")
            }
            Self::Exhausted { failed } => with_failed("advance=exhausted".to_owned(), failed),
            Self::InvalidPlan { code } => format!("advance=invalid_plan; code={code}"),
            Self::Inactive => "advance=inactive".to_owned(),
        }
    }

    /// Pause summary for states that cannot advance and must not be woken or repaired by the
    /// service. wake_condition_present is false only for a CI delivery wait without a scheduled
    /// recheck. Returns None for states handled by the corrective-reminder path.
    pub fn terminal_blocker(&self, wake_condition_present: bool) -> Option<String> {
        match self {
            Self::InvalidPlan { code } => Some(format!(
                "The stored Crew goal plan is invalid (code={code}); no work was started and no task was fabricated. Resume after correcting the plan. {}",
                self.detail()
            )),
            Self::Exhausted { .. } => Some(format!(
                "The Crew goal has no usable next step because its attempt budget is exhausted. Review the evidence before resuming. {}",
                self.detail()
            )),
            Self::Blocked {
                reason: GoalBlockReason::StaleWait,
                ..
            } => Some(format!(
                "The Crew goal has a stale wait: a live attempt no longer has current prerequisites or was superseded. Resume after reviewing it. {}",
                self.detail()
            )),
            Self::DeliveryWaiting { .. } if !wake_condition_present => Some(format!(
                "The Crew goal is waiting for CI without a scheduled recheck (missing_wake_condition). Resume to check the delivery again. {}",
                self.detail()
            )),
            _ => None,
        }
    }

    /// Prompt for one corrective planning turn, with closed advance/blocker codes and the allowed
    /// next outcomes. It explicitly rejects a text-only reply as completion or progress.
    pub fn corrective_prompt(&self, goal_id: &str) -> String {
        let next = match self {
            Self::AwaitingCompletion => {
                "Every step has current passing evidence. Call action=complete with a summary, or action=ask if a person decision is required. Do not dispatch more work."
            }
            Self::Blocked { .. } => {
                "No step is ready. Review the failed or blocked steps; retry only with a changed approach, or call action=ask for a person decision or an explicit incomplete outcome."
            }
            _ => {
                "Dispatch all ready steps now, call action=complete only when every step has current passing evidence, or call action=ask for a person decision or an explicit incomplete/blocked outcome."
            }
        };
        format!(
            "<crew-goal-wake id=\"{goal_id}\"/>\nThe active Crew goal has no running workers. {}. Read crew_delegate(action=\"status\"). {next} A text-only reply does not complete or advance the goal.",
            self.detail()
        )
    }

    /// Blocker-named pause used after the single corrective planning turn made no progress.
    pub fn corrective_pause_reason(&self) -> String {
        format!(
            "The lead did not advance the goal after one corrective planning turn (no_progress_after_corrective_turn). {}. Resume with guidance, a changed approach, or action=ask for a person decision.",
            self.detail()
        )
    }
}

/// Classify a goal without reading clocks, the queue, leases or wake state. Pure: the same goal
/// always produces the same result. Order: non-active, invalid topology, live waits, all passed,
/// attempt budget, claimable steps, defensive no-ready-work.
pub fn classify(goal: &CrewGoal) -> GoalAdvance {
    if goal.state != "active" {
        return if goal.state == "exhausted" {
            GoalAdvance::Exhausted {
                failed: failed_steps(goal),
            }
        } else {
            GoalAdvance::Inactive
        };
    }
    if let Some(code) = invalid_plan_code(&goal.plan) {
        return GoalAdvance::InvalidPlan { code };
    }
    let failed = failed_steps(goal);
    let mut stale: Vec<String> = Vec::new();
    let mut valid: Vec<String> = Vec::new();
    let mut delivery: Option<(String, String)> = None;
    for attempt in goal.attempts.iter().filter(|attempt| live(attempt)) {
        let Some(step) = goal
            .plan
            .steps
            .iter()
            .find(|step| step.id == attempt.step_id)
        else {
            push_unique(&mut stale, &attempt.step_id);
            continue;
        };
        let prerequisites_current = step.depends_on.iter().all(|dep| passed(goal, dep));
        if attempt.superseded_at.is_some() || !prerequisites_current {
            push_unique(&mut stale, &step.id);
            continue;
        }
        if is_ci_wait(attempt, step) {
            delivery = Some((step.id.clone(), attempt.task_id.clone()));
        } else {
            push_unique(&mut valid, &step.id);
        }
    }
    if !valid.is_empty() {
        return GoalAdvance::Waiting {
            steps: plan_order(goal, valid),
        };
    }
    if let Some((step, task)) = delivery {
        return GoalAdvance::DeliveryWaiting { step, task };
    }
    if !stale.is_empty() {
        return GoalAdvance::Blocked {
            reason: GoalBlockReason::StaleWait,
            steps: plan_order(goal, stale),
            failed,
        };
    }
    if goal.plan.steps.iter().all(|step| passed(goal, &step.id)) {
        return GoalAdvance::AwaitingCompletion;
    }
    if spent_budget(goal).is_some() {
        return GoalAdvance::Exhausted { failed };
    }
    let ready: Vec<String> = goal
        .plan
        .steps
        .iter()
        .filter(|step| step_claimable(goal, step))
        .map(|step| step.id.clone())
        .collect();
    if !ready.is_empty() {
        return GoalAdvance::Ready {
            steps: ready,
            failed,
        };
    }
    let unpassed: Vec<String> = goal
        .plan
        .steps
        .iter()
        .filter(|step| !passed(goal, &step.id))
        .map(|step| step.id.clone())
        .collect();
    GoalAdvance::Blocked {
        reason: GoalBlockReason::NoReadyWork,
        steps: unpassed,
        failed,
    }
}

/// In-memory identity of current goal progress: plan shape, baseline and the currently passed
/// steps with their evidence first line and writer tip. It deliberately excludes attempt counts,
/// failures, timestamps and wall clocks, so a failed retry does not re-arm the corrective attempt.
pub fn progress_key(goal: &CrewGoal) -> String {
    let mut text = format!(
        "crew-goal-progress:v1\n{}\n{}\n",
        goal.id, goal.baseline_head
    );
    for step in &goal.plan.steps {
        text.push_str(&step.id);
        text.push('\n');
        text.push_str(&step.kind);
        text.push('\n');
        for dep in &step.depends_on {
            text.push_str(dep);
            text.push(',');
        }
        text.push('\n');
        if let Some(attempt) = passed_attempt(goal, &step.id) {
            text.push_str("passed\n");
            text.push_str(attempt.writer_head.as_deref().unwrap_or("-"));
            text.push('\n');
            let first = attempt
                .evidence
                .as_deref()
                .and_then(|text| text.lines().next())
                .unwrap_or_default();
            text.extend(first.chars().take(MAX_EVIDENCE_KEY_CHARS));
            text.push('\n');
        } else {
            text.push_str("unpassed\n");
        }
    }
    sha256_hex(text.as_bytes())
}

/// Closed code for a stored plan that no longer satisfies the creation topology rules. Mirrors
/// plan::validate structural checks; the create path already enforces them, so this only rejects
/// legacy/corrupted stored goals without inventing or repairing steps.
fn invalid_plan_code(plan: &CrewGoalPlan) -> Option<&'static str> {
    if plan.objective.trim().is_empty()
        || plan.objective.chars().count() > 200
        || plan.objective.contains(['\n', '\r'])
    {
        return Some("invalid_objective");
    }
    if plan.acceptance.trim().is_empty()
        || plan.acceptance.chars().count() > 2000
        || plan.acceptance.contains(['\n', '\r'])
    {
        return Some("invalid_acceptance");
    }
    if !matches!(plan.delivery.as_str(), "patch" | "pr" | "merge") {
        return Some("invalid_delivery");
    }
    if plan.steps.len() < 3 {
        return Some("too_few_steps");
    }
    if plan.steps.len() > 24 {
        return Some("too_many_steps");
    }
    let mut ids: BTreeSet<&str> = BTreeSet::new();
    for step in &plan.steps {
        if !(1..=48).contains(&step.id.len())
            || !step
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !ids.insert(step.id.as_str())
        {
            return Some("invalid_step_id");
        }
        if step.title.trim().is_empty() || step.title.chars().count() > 200 {
            return Some("invalid_step_title");
        }
        if !matches!(step.kind.as_str(), "work" | "check" | "review" | "delivery") {
            return Some("invalid_step_kind");
        }
    }
    for step in &plan.steps {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for dep in &step.depends_on {
            if !ids.contains(dep.as_str()) {
                return Some("unknown_dependency");
            }
            if !seen.insert(dep) {
                return Some("duplicate_dependency");
            }
        }
    }
    if super::secret_check(plan).is_err() {
        return Some("secret_in_plan");
    }
    let mut ready: BTreeSet<&str> = BTreeSet::new();
    loop {
        let before = ready.len();
        for step in &plan.steps {
            if step
                .depends_on
                .iter()
                .all(|dep| ready.contains(dep.as_str()))
            {
                ready.insert(step.id.as_str());
            }
        }
        if ready.len() == before {
            break;
        }
    }
    if ready.len() != plan.steps.len() {
        return Some("circular_dependency");
    }
    if !plan.steps.iter().any(|step| step.kind == "work") {
        return Some("missing_work");
    }
    let deliveries = plan
        .steps
        .iter()
        .filter(|step| step.kind == "delivery")
        .count();
    if deliveries != usize::from(plan.delivery != "patch") {
        return Some("bad_delivery_count");
    }
    for step in &plan.steps {
        let downstream = plan::affected(plan, &step.id);
        let follows = |kind: &str| {
            plan.steps
                .iter()
                .any(|s| s.kind == kind && downstream.contains(s.id.as_str()))
        };
        if step.kind == "work" && !(follows("check") && follows("review")) {
            return Some("missing_check_or_review");
        }
        if deliveries == 1 && !follows("delivery") {
            return Some("delivery_not_last");
        }
    }
    None
}

/// Mirrors the claim rule without mutating the goal: an unpassed step whose prerequisites are
/// current, or a passed work step reopened only by a currently failed downstream check/review
/// (which claim would supersede and repair).
fn step_claimable(goal: &CrewGoal, step: &CrewGoalStep) -> bool {
    // claim checks prerequisites before it considers reopening passed work; mirror that order.
    if !step.depends_on.iter().all(|dep| passed(goal, dep)) {
        return false;
    }
    if passed(goal, &step.id) {
        if step.kind != "work" {
            return false;
        }
        let affected = plan::affected(&goal.plan, &step.id);
        return goal.plan.steps.iter().any(|candidate| {
            matches!(candidate.kind.as_str(), "check" | "review")
                && affected.contains(candidate.id.as_str())
                && goal
                    .attempts
                    .iter()
                    .rev()
                    .find(|attempt| attempt.step_id == candidate.id)
                    .is_some_and(|attempt| {
                        attempt.state == "failed" && attempt.superseded_at.is_none()
                    })
        });
    }
    true
}

fn passed_attempt<'a>(goal: &'a CrewGoal, step_id: &str) -> Option<&'a CrewGoalAttempt> {
    goal.attempts.iter().rev().find(|attempt| {
        attempt.step_id == step_id
            && attempt.state == "succeeded"
            && attempt.superseded_at.is_none()
    })
}

/// Steps whose latest attempt is a non-superseded failed/cancelled/interrupted attempt.
fn failed_steps(goal: &CrewGoal) -> Vec<String> {
    goal.plan
        .steps
        .iter()
        .filter(|step| {
            goal.attempts
                .iter()
                .rev()
                .find(|attempt| attempt.step_id == step.id)
                .is_some_and(|attempt| {
                    attempt.superseded_at.is_none()
                        && matches!(
                            attempt.state.as_str(),
                            "failed" | "cancelled" | "interrupted"
                        )
                })
        })
        .map(|step| step.id.clone())
        .collect()
}

/// Recognizes the CI wait marker by its prefix only. The core idle policy re-validates the full
/// two-part "Waiting for CI <digest> <run>" marker with delivery_wait::pending and the scheduled
/// recheck before accepting it; this pure crate cannot depend on that core parser.
fn is_ci_wait(attempt: &CrewGoalAttempt, step: &CrewGoalStep) -> bool {
    attempt.state == "running"
        && attempt.bot_id == "chief"
        && step.kind == "delivery"
        && attempt
            .evidence
            .as_deref()
            .and_then(|text| text.lines().next())
            .is_some_and(|line| line.starts_with("Waiting for CI "))
}

fn plan_order(goal: &CrewGoal, ids: Vec<String>) -> Vec<String> {
    goal.plan
        .steps
        .iter()
        .filter(|step| ids.contains(&step.id))
        .map(|step| step.id.clone())
        .collect()
}

fn push_unique(ids: &mut Vec<String>, id: &str) {
    if !ids.iter().any(|existing| existing == id) {
        ids.push(id.to_owned());
    }
}

fn ids(values: &[String]) -> String {
    if values.is_empty() {
        return "[]".to_owned();
    }
    let shown = values
        .iter()
        .take(MAX_BLOCKER_IDS)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(",");
    let extra = values.len().saturating_sub(MAX_BLOCKER_IDS);
    if extra > 0 {
        format!("[{shown}](+{extra} more)")
    } else {
        format!("[{shown}]")
    }
}

fn with_failed(base: String, failed: &[String]) -> String {
    if failed.is_empty() {
        base
    } else {
        format!("{base}; failed={}", ids(failed))
    }
}

#[cfg(test)]
mod tests;
