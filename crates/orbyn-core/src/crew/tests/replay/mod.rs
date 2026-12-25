//! Baseline replay cases from the approved Crew orchestration plan (section 'Required replay
//! tests before sign-off'). The world is the invented project `Lighthouse`: invented titles,
//! paths, identities and content only. Event order, state transitions and counts follow the
//! plan; nothing here reproduces a real session's transcript, prompts, tool output or paths.
//!
//! These are characterization tests recorded against the baseline, then kept as regressions.
//! Each file's header names what the baseline already handles and which expectation is a gap.

mod chief_idle;
mod compaction_handoff;
mod interrupted;
mod late_assignment;
mod lists;

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    CrewGoalPlan, CrewGoalStep, SessionPlan, SessionPlanState, SessionPlanStep, UpdateSessionPlan,
};

use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, World, world};

/// The invented project whose release readiness is replayed.
pub(super) const PROJECT: &str = "Lighthouse";
/// The invented Chief thread title and saved plan title.
pub(super) const CHIEF_TITLE: &str = "Prepare the release readiness review";
/// A synthetic commit ID used only as recorded evidence text, never a real repository object.
pub(super) const HEAD: &str = "1111111111111111111111111111111111111111";

/// The fake engine's turn script shared by the replay tests.
pub(super) type Script = Arc<dyn Fn(usize, &Path) -> Turn + Send + Sync>;

pub(super) fn arc<F>(f: F) -> Script
where
    F: Fn(usize, &Path) -> Turn + Send + Sync + 'static,
{
    Arc::new(f)
}

/// A real `Core` on the fake engine, in the invented Lighthouse project.
pub(super) async fn lighthouse(script: Script) -> World {
    let w = world(true, script).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    w.core.rename_project(&project, PROJECT).unwrap();
    w
}

/// The eight shared board steps: work, check and review for the Lighthouse release.
pub(super) fn board() -> CrewGoalPlan {
    let step = |id: &str, title: &str, kind: &str, deps: &[&str]| CrewGoalStep {
        id: id.to_owned(),
        title: title.to_owned(),
        kind: kind.to_owned(),
        depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
        ..Default::default()
    };
    CrewGoalPlan {
        objective: CHIEF_TITLE.to_owned(),
        acceptance: "Release checklist and calibration evidence are reviewed.".to_owned(),
        delivery: "patch".to_owned(),
        steps: vec![
            step("T-controls", "Shared controls", "work", &[]),
            step("T-docs", "Release checklist", "work", &[]),
            step("T-fixtures", "Calibration fixtures", "work", &[]),
            step("T-a11y", "Accessibility pass", "work", &["T-controls"]),
            step(
                "T-review",
                "Independent controls review",
                "review",
                &["T-controls"],
            ),
            step(
                "T-integrate",
                "Integrate controls and review notes",
                "work",
                &["T-a11y", "T-review"],
            ),
            step(
                "T-verify",
                "Run release checks",
                "check",
                &["T-integrate", "T-docs", "T-fixtures"],
            ),
            step("T-final", "Final readiness review", "review", &["T-verify"]),
        ],
    }
}

/// A synthetic Chief plan of `entries` steps, with `done` completed and `active` in progress.
pub(super) fn plan_with(entries: usize, done: usize, active: usize, label: &str) -> SessionPlan {
    let steps = (1..=entries)
        .map(|n| {
            let status = if n <= done {
                "completed"
            } else if n <= done.saturating_add(active) {
                "in_progress"
            } else {
                "pending"
            };
            SessionPlanStep {
                id: format!("P-{n}"),
                title: format!("{label} {n}"),
                completed: n <= done,
                status: Some(status.to_owned()),
                ..Default::default()
            }
        })
        .collect();
    SessionPlan {
        id: String::new(),
        title: CHIEF_TITLE.to_owned(),
        markdown: "- [ ] Lighthouse release readiness".to_owned(),
        constraints: String::new(),
        steps,
    }
}

/// Applies the next Chief plan revision exactly, keeping the stored plan's id.
pub(super) fn replace_plan(w: &World, plan: SessionPlan) -> SessionPlanState {
    let state = w.core.store.session_plan(&w.lead).unwrap();
    let mut next = plan;
    if let Some(old) = &state.plan {
        next.id.clone_from(&old.id);
    }
    w.core
        .store
        .update_session_plan(
            &w.lead,
            &UpdateSessionPlan {
                expected_revision: state.revision,
                plan: Some(next),
            },
        )
        .unwrap()
}

/// Keep reviews independent of the U2 builder, including prerequisite checks.
pub(super) fn claim_step(
    w: &World,
    goal_id: &str,
    step: &str,
    task: &str,
) -> crate::error::Result<orbyn_contracts::CrewGoal> {
    let (bot, reason) = match step {
        "T-review" | "T-final" | "u1-review" => ("U4", "Reviews the work independently."),
        _ => ("U2", "Owns the shared controls."),
    };
    w.core
        .store
        .claim_crew_goal_step(&w.lead, goal_id, step, task, bot, bot, reason)
}

/// Record an attempt as started on the fake engine.
pub(super) fn start_attempt(w: &World, task: &str) {
    w.core
        .store
        .start_crew_goal_bot(
            &w.lead,
            task,
            Some("Started on the shared controls."),
            "alpha",
            &Default::default(),
        )
        .unwrap();
}

/// Complete an attempt with the synthetic current-head evidence.
pub(super) fn succeed_attempt(w: &World, task: &str, head: &str) {
    w.core
        .store
        .mark_crew_goal_attempt(
            &w.lead,
            task,
            "succeeded",
            Some(&format!("Verified HEAD {head}")),
        )
        .unwrap();
}

/// A minimal three-step board: one work step with its check and review downstream.
pub(super) fn single_lane() -> CrewGoalPlan {
    CrewGoalPlan {
        objective: "Recover the interrupted release check".to_owned(),
        acceptance: "The interrupted check is completed once.".to_owned(),
        delivery: "patch".to_owned(),
        steps: vec![
            CrewGoalStep {
                id: "u1-work".into(),
                title: "Recover the interrupted checklist".into(),
                kind: "work".into(),
                depends_on: Vec::new(),

                ..Default::default()
            },
            CrewGoalStep {
                id: "u1-check".into(),
                title: "Re-run the release check".into(),
                kind: "check".into(),
                depends_on: vec!["u1-work".into()],

                ..Default::default()
            },
            CrewGoalStep {
                id: "u1-review".into(),
                title: "Review the recovered result".into(),
                kind: "review".into(),
                depends_on: vec!["u1-check".into()],

                ..Default::default()
            },
        ],
    }
}

/// A worker thread in the invented project, titled as a Crew bot session.
pub(super) fn crew_child(w: &World, bot: &str) -> String {
    let parent = w.core.store.thread(&w.lead).unwrap();
    w.core
        .store
        .create_thread(crate::store::NewThread {
            project_id: parent.project_id,
            title: format!("Crew @{bot}"),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id
}

#[test]
fn plan_with_marks_all_requested_active_steps_in_progress() {
    let p = plan_with(6, 2, 3, "Step");
    let statuses: Vec<Option<&str>> = p.steps.iter().map(|s| s.status.as_deref()).collect();
    assert_eq!(
        statuses,
        vec![
            Some("completed"),
            Some("completed"),
            Some("in_progress"),
            Some("in_progress"),
            Some("in_progress"),
            Some("pending"),
        ]
    );
    let zero = plan_with(3, 1, 0, "Step");
    assert_eq!(
        zero.steps
            .iter()
            .filter(|s| s.status.as_deref() == Some("in_progress"))
            .count(),
        0
    );
}
