//! Automatic Chief of Staff `SessionPlan` attachment, merge-safe updates, and live sync.
//!
//! Keeps a parent thread's attached `SessionPlan` in sync with `CrewGoal` plans and direct
//! `crew_delegate` dispatches/outcomes while preserving all human-authored plan fields and
//! respecting explicit human detach (`revision > 0 && plan.is_none()`).

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{
    CrewGoal, SessionPlan, SessionPlanState, SessionPlanStep, Thread, UpdateSessionPlan,
};

use crate::app::Core;
use crate::error::CoreError;

const MAX_PLAN_SYNC_RETRIES: usize = 3;
const MAX_PLAN_STEPS: usize = 100;
const MAX_TITLE_CHARS: usize = 200;
const MAX_STEP_TITLE_CHARS: usize = 120;
const MAX_STEP_ID_CHARS: usize = 64;
const MAX_OWNER_CHARS: usize = 128;
const MAX_FIELD_BYTES: usize = 2048;
const MAX_TOTAL_FIELD_BYTES: usize = 16384;

impl Core {
    /// Notifies goal subscribers and syncs the parent thread's `SessionPlan` from the current goal.
    pub(in crate::crew) fn notify_goal_and_sync_plan(&self, thread_id: &str) {
        self.notify_goal_and_sync_plan_attach(thread_id, false);
    }

    /// Notifies goal subscribers after a `handle_goal_action` call, attaching even if a prior
    /// plan was detached when the action created a new goal (`action == "plan"`).
    pub(super) fn notify_goal_action(&self, thread_id: &str, args: &serde_json::Value) {
        let attach_if_detached =
            args.get("action").and_then(serde_json::Value::as_str) == Some("plan");
        self.notify_goal_and_sync_plan_attach(thread_id, attach_if_detached);
    }

    /// Notifies goal subscribers and syncs the parent thread's `SessionPlan` from the current goal.
    /// When `attach_if_detached` is true (a brand-new `CrewGoal` created via `Action::Plan`), a
    /// previously detached plan (`revision > 0 && plan.is_none()`) is freshly attached.
    pub(super) fn notify_goal_and_sync_plan_attach(
        &self,
        thread_id: &str,
        attach_if_detached: bool,
    ) {
        self.crew_channels.notify_goal(thread_id);
        self.sync_session_plan_from_current_goal(thread_id, attach_if_detached);
    }

    pub(super) fn sync_session_plan_from_current_goal(
        &self,
        thread_id: &str,
        attach_if_detached: bool,
    ) {
        let Ok(Some(goal)) = self.store.crew_goal(thread_id) else {
            return;
        };
        self.sync_session_plan_from_goal(thread_id, &goal, attach_if_detached);
    }

    /// Auto-attaches or merge-updates the parent thread's `SessionPlan` from a `CrewGoal`.
    pub(super) fn sync_session_plan_from_goal(
        &self,
        thread_id: &str,
        goal: &CrewGoal,
        attach_if_detached: bool,
    ) {
        if goal.plan.steps.is_empty() {
            return;
        }
        let goal_title = truncate_chars(goal.plan.objective.trim(), MAX_TITLE_CHARS);
        let goal_title = if goal_title.is_empty() {
            "Crew goal".to_owned()
        } else {
            goal_title
        };
        let goal_markdown = format_goal_markdown(goal);
        let acceptance = goal.plan.acceptance.trim();
        let acceptance_budget = !acceptance.is_empty()
            && acceptance.len() <= MAX_FIELD_BYTES
            && acceptance.len().saturating_mul(goal.plan.steps.len()) <= MAX_TOTAL_FIELD_BYTES;
        let last_idx = goal.plan.steps.len().saturating_sub(1);

        let goal_steps: Vec<(SessionPlanStep, Option<String>)> = goal
            .plan
            .steps
            .iter()
            .enumerate()
            .map(|(idx, step)| {
                let attempt = goal
                    .attempts
                    .iter()
                    .rev()
                    .find(|a| a.step_id == step.id && a.superseded_at.is_none())
                    .or_else(|| goal.attempts.iter().rev().find(|a| a.step_id == step.id));
                let status = match attempt.map(|a| a.state.as_str()) {
                    Some("queued") => "pending",
                    Some("running") => "in_progress",
                    Some("succeeded") => "completed",
                    Some("failed") => "failed",
                    Some("cancelled" | "interrupted") => "cancelled",
                    _ if goal.state == "stopped" => "cancelled",
                    _ => "pending",
                };
                let completed = status == "completed";
                let owner_bot = attempt.map(|a| truncate_chars(&a.bot_id, MAX_OWNER_CHARS));
                let step_acceptance = if !acceptance.is_empty()
                    && (acceptance_budget || idx == last_idx || step.kind != "work")
                {
                    Some(truncate_bytes(acceptance, MAX_FIELD_BYTES))
                } else {
                    None
                };
                let fallback_ev = attempt
                    .and_then(|a| a.evidence.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| truncate_bytes(s, MAX_FIELD_BYTES))
                    .or_else(|| {
                        owner_bot
                            .as_deref()
                            .map(|bot| format!("Completed by @{bot}"))
                    });
                let depends_on = if step.depends_on.is_empty() {
                    None
                } else {
                    Some(
                        step.depends_on
                            .iter()
                            .map(|dep| truncate_chars(dep, MAX_STEP_ID_CHARS))
                            .collect(),
                    )
                };
                let plan_step = SessionPlanStep {
                    id: truncate_chars(&step.id, MAX_STEP_ID_CHARS),
                    title: truncate_chars(step.title.trim(), 300),
                    completed,
                    depends_on,
                    acceptance: step_acceptance,
                    evidence: None,
                    owner_bot,
                    status: Some(status.to_owned()),
                };
                (plan_step, fallback_ev)
            })
            .collect();

        self.mutate_session_plan(thread_id, |state| {
            let mut plan = match &state.plan {
                Some(existing) => existing.clone(),
                None if state.revision == 0 || attach_if_detached => SessionPlan {
                    id: String::new(),
                    title: goal_title.clone(),
                    markdown: goal_markdown.clone(),
                    constraints: String::new(),
                    steps: Vec::new(),
                },
                None => return None,
            };

            if plan.title.trim().is_empty() {
                plan.title.clone_from(&goal_title);
            }
            if plan.markdown.trim().is_empty() {
                plan.markdown.clone_from(&goal_markdown);
            }

            for (gstep, fallback_ev) in &goal_steps {
                if let Some(existing) = plan.steps.iter_mut().find(|s| s.id == gstep.id) {
                    existing.status.clone_from(&gstep.status);
                    existing.completed = gstep.completed;
                    if gstep.owner_bot.is_some() {
                        existing.owner_bot.clone_from(&gstep.owner_bot);
                    }
                    if existing.acceptance.is_none() && gstep.acceptance.is_some() {
                        existing.acceptance.clone_from(&gstep.acceptance);
                    }
                    if existing.depends_on.is_none() && gstep.depends_on.is_some() {
                        existing.depends_on.clone_from(&gstep.depends_on);
                    }
                    if existing.completed
                        && is_nonempty(&existing.acceptance)
                        && !is_nonempty(&existing.evidence)
                    {
                        existing.evidence = Some(
                            fallback_ev
                                .clone()
                                .unwrap_or_else(|| "Completed".to_owned()),
                        );
                    }
                } else if plan.steps.len() < MAX_PLAN_STEPS {
                    let mut next = gstep.clone();
                    if next.completed
                        && is_nonempty(&next.acceptance)
                        && !is_nonempty(&next.evidence)
                    {
                        next.evidence = Some(
                            fallback_ev
                                .clone()
                                .unwrap_or_else(|| "Completed".to_owned()),
                        );
                    }
                    plan.steps.push(next);
                }
            }

            enforce_plan_invariants(&mut plan);
            Some(plan)
        });
    }

    /// Auto-attaches or merge-updates the parent thread's `SessionPlan` on Chief of Staff
    /// `crew_delegate` dispatch.
    pub(super) fn sync_session_plan_on_delegate(
        &self,
        thread: &Thread,
        task_id: &str,
        explicit_step_id: Option<&str>,
        bot_id: &str,
        prompt: &str,
        goal_step: bool,
    ) {
        if goal_step {
            self.sync_session_plan_from_current_goal(&thread.id, false);
            return;
        }
        let step_id = explicit_step_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(task_id);
        let step_id = truncate_chars(step_id, MAX_STEP_ID_CHARS);
        let step_title = derive_step_title(prompt, bot_id);
        let owner = truncate_chars(bot_id, MAX_OWNER_CHARS);
        let plan_title = derive_plan_title(&thread.title, &step_title);
        let initial_md = format!("- [ ] {step_title} (@{owner})");

        self.mutate_session_plan(&thread.id, |state| {
            let mut plan = match &state.plan {
                Some(existing) => existing.clone(),
                None if state.revision == 0 => SessionPlan {
                    id: String::new(),
                    title: plan_title.clone(),
                    markdown: initial_md.clone(),
                    constraints: String::new(),
                    steps: Vec::new(),
                },
                // Human explicitly detached the plan (`revision > 0 && plan.is_none()`).
                None => return None,
            };

            if let Some(existing) = plan.steps.iter_mut().find(|s| s.id == step_id) {
                existing.owner_bot = Some(owner.clone());
                existing.status = Some("in_progress".to_owned());
                existing.completed = false;
            } else if plan.steps.len() < MAX_PLAN_STEPS {
                plan.steps.push(SessionPlanStep {
                    id: step_id.clone(),
                    title: step_title.clone(),
                    completed: false,
                    owner_bot: Some(owner.clone()),
                    status: Some("in_progress".to_owned()),
                    ..Default::default()
                });
            }

            enforce_plan_invariants(&mut plan);
            Some(plan)
        });
    }

    /// Syncs a delegated bot step's live status (`in_progress` | `completed` | `failed` |
    /// `cancelled`) on an already-attached `SessionPlan`. Never reattaches a detached plan.
    pub(super) fn sync_session_plan_step_status(
        &self,
        thread_id: &str,
        task_id: &str,
        bot_id: &str,
        status: &str,
        evidence_fallback: Option<&str>,
        goal_step: bool,
    ) {
        if goal_step
            || self
                .store
                .crew_goal(thread_id)
                .ok()
                .flatten()
                .is_some_and(|g| g.attempts.iter().any(|a| a.task_id == task_id))
        {
            self.sync_session_plan_from_current_goal(thread_id, false);
            return;
        }
        let step_id = truncate_chars(task_id, MAX_STEP_ID_CHARS);
        let owner = truncate_chars(bot_id, MAX_OWNER_CHARS);
        let completed = status == "completed";

        self.mutate_session_plan(thread_id, |state| {
            let existing = state.plan.as_ref()?;
            let idx = existing.steps.iter().position(|s| s.id == step_id)?;
            let mut plan = existing.clone();
            let step = &mut plan.steps[idx];
            if step.owner_bot.is_none() {
                step.owner_bot = Some(owner.clone());
            }
            step.status = Some(status.to_owned());
            step.completed = completed;
            if completed && is_nonempty(&step.acceptance) && !is_nonempty(&step.evidence) {
                let note = evidence_fallback
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| truncate_bytes(s, MAX_FIELD_BYTES))
                    .unwrap_or_else(|| format!("Completed by @{owner}"));
                step.evidence = Some(note);
            }
            enforce_plan_invariants(&mut plan);
            Some(plan)
        });
    }

    fn mutate_session_plan<F>(&self, thread_id: &str, mut mutate: F) -> Option<SessionPlanState>
    where
        F: FnMut(&SessionPlanState) -> Option<SessionPlan>,
    {
        for attempt in 0..=MAX_PLAN_SYNC_RETRIES {
            let state = match self.store.session_plan(thread_id) {
                Ok(state) => state,
                Err(err) => {
                    tracing::warn!(%err, thread_id, "could not read session plan for auto-sync");
                    return None;
                }
            };
            let next_plan = mutate(&state)?;
            if state.plan.as_ref() == Some(&next_plan) {
                return None;
            }
            let update = UpdateSessionPlan {
                expected_revision: state.revision,
                plan: Some(next_plan),
            };
            match self.store.update_session_plan(thread_id, &update) {
                Ok(saved) => {
                    self.notify_session_plan_changed(thread_id);
                    return Some(saved);
                }
                Err(CoreError::SessionPlanConflict) if attempt < MAX_PLAN_SYNC_RETRIES => {
                    continue;
                }
                Err(err) => {
                    tracing::warn!(%err, thread_id, "could not auto-sync session plan");
                    return None;
                }
            }
        }
        None
    }
}

fn is_nonempty(field: &Option<String>) -> bool {
    field.as_deref().is_some_and(|s| !s.trim().is_empty())
}

fn format_goal_markdown(goal: &CrewGoal) -> String {
    let mut md = format!(
        "## Objective\n{}\n\n## Acceptance\n{}\n\n## Delivery\n{}",
        goal.plan.objective.trim(),
        goal.plan.acceptance.trim(),
        goal.plan.delivery.trim()
    );
    if let Some(summary) = goal
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        md.push_str("\n\n## Summary\n");
        md.push_str(summary);
    }
    truncate_bytes(&md, 64 * 1024)
}

fn derive_step_title(prompt: &str, bot_id: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .trim_start_matches(['#', '-', '*', ' '])
        .trim();
    if line.is_empty() {
        truncate_chars(&format!("Delegate to @{bot_id}"), MAX_STEP_TITLE_CHARS)
    } else {
        truncate_chars(line, MAX_STEP_TITLE_CHARS)
    }
}

fn derive_plan_title(thread_title: &str, fallback: &str) -> String {
    let trimmed = thread_title.trim();
    if !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("new thread")
        && !trimmed.eq_ignore_ascii_case("untitled")
    {
        truncate_chars(trimmed, MAX_TITLE_CHARS)
    } else {
        truncate_chars(fallback, MAX_TITLE_CHARS)
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Ensures prerequisites reference existing steps, completed steps have all prerequisites
/// completed, and step fields fit total byte caps.
fn enforce_plan_invariants(plan: &mut SessionPlan) {
    let valid_ids: HashSet<String> = plan.steps.iter().map(|s| s.id.clone()).collect();
    for step in &mut plan.steps {
        if let Some(deps) = step.depends_on.as_mut() {
            let mut seen = HashSet::new();
            deps.retain(|dep| {
                dep != &step.id && valid_ids.contains(dep) && seen.insert(dep.clone())
            });
            if deps.is_empty() {
                step.depends_on = None;
            }
        }
    }

    // Repeat until fixed point so multi-hop prerequisites stay valid.
    loop {
        let completed_by_id: HashMap<String, bool> = plan
            .steps
            .iter()
            .map(|s| (s.id.clone(), s.completed))
            .collect();
        let mut changed = false;
        for step in &mut plan.steps {
            if step.completed
                && step
                    .depends_on
                    .iter()
                    .flatten()
                    .any(|dep| completed_by_id.get(dep).is_some_and(|done| !*done))
            {
                step.completed = false;
                if step.status.as_deref() == Some("completed") {
                    step.status = Some("in_progress".to_owned());
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut total_acceptance = 0usize;
    let mut total_evidence = 0usize;
    for step in &mut plan.steps {
        if let Some(acc) = step.acceptance.as_mut() {
            if acc.len() > MAX_FIELD_BYTES {
                *acc = truncate_bytes(acc, MAX_FIELD_BYTES);
            }
            if total_acceptance + acc.len() > MAX_TOTAL_FIELD_BYTES {
                step.acceptance = None;
            } else {
                total_acceptance += acc.len();
            }
        }
        if let Some(ev) = step.evidence.as_mut() {
            if ev.len() > MAX_FIELD_BYTES {
                *ev = truncate_bytes(ev, MAX_FIELD_BYTES);
            }
            if total_evidence + ev.len() > MAX_TOTAL_FIELD_BYTES {
                *ev = truncate_bytes(ev, MAX_TOTAL_FIELD_BYTES.saturating_sub(total_evidence));
            }
            total_evidence += ev.len();
        }
    }
}
