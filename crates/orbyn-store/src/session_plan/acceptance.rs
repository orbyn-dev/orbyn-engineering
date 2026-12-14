//! Evidence is a private human note. It cannot prove a worker verified a step.
use std::collections::{HashMap, HashSet};

use orbyn_contracts::{SessionPlan, SessionPlanStep};

use crate::error::{CoreError, Result};

fn text(field: &Option<String>) -> &str {
    field.as_deref().unwrap_or_default().trim()
}

const VALID_STATUSES: [&str; 5] = ["pending", "in_progress", "completed", "failed", "cancelled"];

pub(super) fn validate(plan: &SessionPlan) -> Result<()> {
    let mut totals = [0; 2];
    for step in &plan.steps {
        for (field, total) in [&step.acceptance, &step.evidence]
            .into_iter()
            .zip(&mut totals)
        {
            let bytes = field.as_ref().map_or(0, String::len);
            *total += bytes;
            if bytes > 2048 || *total > 16384 {
                return Err(CoreError::Invalid("Keep acceptance criteria and evidence notes each within 2 KiB per step and 16 KiB per plan.".into()));
            }
        }
        if let Some(owner) = step.owner_bot.as_deref()
            && owner.chars().count() > 128
        {
            return Err(CoreError::Invalid(
                "Keep step owner_bot within 128 characters.".into(),
            ));
        }
        if let Some(status) = step.status.as_deref() {
            if !VALID_STATUSES.contains(&status) {
                return Err(CoreError::Invalid(
                    "Use a valid step status (pending, in_progress, completed, failed, cancelled)."
                        .into(),
                ));
            }
            if step.completed != (status == "completed") {
                return Err(CoreError::Invalid(
                    "Step completed flag must match step status.".into(),
                ));
            }
        }
        if step.completed && !text(&step.acceptance).is_empty() && text(&step.evidence).is_empty() {
            return Err(CoreError::Invalid(
                "Add an evidence note before completing a step with acceptance criteria.".into(),
            ));
        }
    }
    Ok(())
}

fn requirements_changed(previous: &SessionPlanStep, step: &SessionPlanStep) -> bool {
    previous.title != step.title
        || text(&previous.acceptance) != text(&step.acceptance)
        || previous.depends_on.iter().flatten().collect::<HashSet<_>>()
            != step.depends_on.iter().flatten().collect::<HashSet<_>>()
}

// Call only on a validated graph. Propagate invalidation even through a
// prerequisite whose own completion has already been freshly documented.
fn affected(plan: &SessionPlan, mut ids: HashSet<String>) -> HashSet<String> {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for step in &plan.steps {
        for id in step.depends_on.iter().flatten() {
            children.entry(id).or_default().push(&step.id);
        }
    }
    let mut queue: Vec<_> = ids.iter().cloned().collect();
    while let Some(id) = queue.pop() {
        for &child in children.get(id.as_str()).into_iter().flatten() {
            if ids.insert(child.to_owned()) {
                queue.push(child.to_owned());
            }
        }
    }
    ids
}

pub(super) fn revise(old: &SessionPlan, next: &mut SessionPlan) -> Result<()> {
    if next.steps.len() > 100 {
        return Err(CoreError::Invalid("Use up to 100 plan steps.".into()));
    }
    let prior: HashMap<_, _> = old.steps.iter().map(|step| (&step.id, step)).collect();
    for step in &mut next.steps {
        if let Some(previous) = prior.get(&step.id) {
            if step.acceptance.is_none() {
                step.acceptance.clone_from(&previous.acceptance);
            }
            if step.evidence.is_none() {
                step.evidence.clone_from(&previous.evidence);
            }
            if step.owner_bot.is_none() {
                step.owner_bot.clone_from(&previous.owner_bot);
            }
            if step.status.is_none() {
                if let Some(prev_status) = previous.status.as_deref() {
                    step.status = Some(if step.completed {
                        "completed".into()
                    } else if prev_status == "completed" {
                        "pending".into()
                    } else {
                        prev_status.to_owned()
                    });
                }
            } else if step.completed != previous.completed && step.status == previous.status {
                if step.completed {
                    step.status = Some("completed".into());
                } else if previous.status.as_deref() == Some("completed") {
                    step.status = Some("pending".into());
                }
            }
        }
    }
    super::validate(next)?;
    let changed = next
        .steps
        .iter()
        .filter(|step| {
            prior
                .get(&step.id)
                .is_some_and(|previous| requirements_changed(previous, step))
        })
        .map(|step| step.id.clone())
        .collect();
    let affected = affected(next, changed);
    for step in &mut next.steps {
        let Some(previous) = prior.get(&step.id).filter(|_| affected.contains(&step.id)) else {
            continue;
        };
        let note = text(&step.evidence);
        let stale = !note.is_empty() && note == text(&previous.evidence);
        if step.completed && (stale || (previous.completed && note.is_empty())) {
            return Err(CoreError::Invalid("A step or its prerequisites changed. Reopen affected steps or add fresh evidence notes.".into()));
        }
        if stale {
            // A later check must not silently reuse evidence from an older requirement.
            step.evidence = None;
        }
    }
    Ok(())
}

pub(super) fn prepare_continuation(plan: &mut SessionPlan) {
    let reopen = affected(
        plan,
        plan.steps
            .iter()
            .filter(|step| step.completed && !text(&step.evidence).is_empty())
            .map(|step| step.id.clone())
            .collect(),
    );
    for step in &mut plan.steps {
        step.evidence = None;
        if reopen.contains(&step.id) {
            step.completed = false;
            if step.status.as_deref() == Some("completed") {
                step.status = Some("pending".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture;
    use orbyn_contracts::{ContinueSessionPlan, SessionPlanStepSearch, UpdateSessionPlan};
    use serde_json::json;

    fn step(id: &str, required: &[&str]) -> SessionPlanStep {
        SessionPlanStep {
            id: id.into(),
            title: format!("Review {id}"),
            completed: true,
            depends_on: Some(required.iter().map(|id| (*id).to_owned()).collect()),
            ..Default::default()
        }
    }

    fn draft() -> SessionPlan {
        let mut first = step("a", &[]);
        first.acceptance = Some("Check every line".into());
        first.evidence = Some("PRIVATE-NOTE".into());
        SessionPlan {
            id: String::new(),
            title: "Check exports".into(),
            constraints: String::new(),
            markdown: String::new(),
            steps: vec![step("c", &["b"]), step("b", &["a"]), first, step("d", &[])],
        }
    }

    #[test]
    fn acceptance_and_evidence_have_independent_utf8_limits() {
        let mut plan = draft();
        plan.steps = (0..8)
            .map(|n| {
                let mut row = step(&n.to_string(), &[]);
                row.acceptance = Some("é".repeat(1024));
                row.evidence = Some("水".repeat(682) + "ab");
                row
            })
            .collect();
        assert!(super::super::validate(&plan).is_ok());
        for criteria in [false, true] {
            let mut extra = step("extra", &[]);
            extra.completed = false;
            if criteria {
                extra.acceptance = Some("x".into());
            } else {
                extra.evidence = Some("x".into());
            }
            plan.steps.push(extra);
            assert!(validate(&plan).is_err());
            plan.steps.pop();
            let mut oversized = draft();
            let row = &mut oversized.steps[2];
            let field = if criteria {
                &mut row.acceptance
            } else {
                &mut row.evidence
            };
            *field = Some("é".repeat(1025));
            assert!(validate(&oversized).is_err());
        }
    }

    #[test]
    fn legacy_writes_retain_notes_and_explicit_clear_requires_valid_completion() {
        let f = fixture();
        let save = |expected_revision, plan| {
            f.store.update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision,
                    plan: Some(plan),
                },
            )
        };
        let mut plan = draft();
        plan.steps[2].evidence = Some("  ".into());
        assert!(matches!(save(0, plan), Err(CoreError::Invalid(_))));
        let mut saved = save(0, draft()).unwrap().plan.unwrap();
        saved.steps[2] = serde_json::from_value(json!({
            "id":"a","title":"Review a","completed":true,"evidence":null
        }))
        .unwrap();
        let mut retained = save(1, saved).unwrap().plan.unwrap();
        assert_eq!(
            retained.steps[2].acceptance.as_deref(),
            Some("Check every line")
        );
        assert_eq!(retained.steps[2].evidence.as_deref(), Some("PRIVATE-NOTE"));
        retained.steps[2].evidence = Some(String::new());
        assert!(save(2, retained.clone()).is_err());
        assert_eq!(f.store.session_plan_history(&f.thread).unwrap().len(), 2);
        retained.steps[2].acceptance = Some(String::new());
        for row in &mut retained.steps {
            row.completed = false;
        }
        let cleared = save(2, retained).unwrap().plan.unwrap();
        assert_eq!(cleared.steps[2].evidence.as_deref(), Some(""));
        assert_eq!(cleared.steps[2].acceptance.as_deref(), Some(""));
    }

    #[test]
    fn changed_requirements_invalidate_downstream_completions_until_rechecked() {
        let old = draft();
        let mut plan = old.clone();
        plan.steps[2].title = "Review source".into();
        plan.steps[2].evidence = Some(" PRIVATE-NOTE ".into());
        assert!(revise(&old, &mut plan).is_err());
        plan.steps[2].evidence = Some("Inspected new source".into());
        plan.steps[1].evidence = Some("Rechecked b".into());
        assert!(revise(&old, &mut plan).is_err());
        plan.steps[0].completed = false;
        assert!(revise(&old, &mut plan).is_ok());
        let mut changed = old.clone();
        changed.steps[1].depends_on = Some(vec!["d".into()]);
        assert!(revise(&old, &mut changed).is_err());
        let mut criteria = old.clone();
        criteria.steps[2].acceptance = Some("Check header too".into());
        assert!(revise(&old, &mut criteria).is_err());
    }

    #[test]
    fn reopening_changed_work_clears_stale_notes_before_the_next_save() {
        let f = fixture();
        let save = |expected_revision, plan| {
            f.store.update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision,
                    plan: Some(plan),
                },
            )
        };
        let mut plan = draft();
        plan.steps[0].evidence = Some("Earlier downstream note".into());
        plan.steps[3].evidence = Some("Still relevant".into());
        let mut changed = save(0, plan).unwrap().plan.unwrap();
        changed.steps[2].acceptance = Some("Check every row twice".into());
        changed.steps[2].evidence = None; // Omission would normally retain the old note.
        changed.steps[0].evidence = Some(" Earlier downstream note ".into());
        changed.steps[1].evidence = Some("Fresh note".into());
        for step in &mut changed.steps[..3] {
            step.completed = false;
        }
        let mut reopened = save(1, changed).unwrap().plan.unwrap();
        assert!(reopened.steps[2].evidence.is_none());
        assert!(reopened.steps[0].evidence.is_none());
        assert_eq!(reopened.steps[1].evidence.as_deref(), Some("Fresh note"));
        assert_eq!(
            reopened.steps[3].evidence.as_deref(),
            Some("Still relevant")
        );
        reopened.steps[2].completed = true;
        assert!(matches!(
            save(2, reopened.clone()),
            Err(CoreError::Invalid(_))
        ));
        let history = f.store.session_plan_history(&f.thread).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(
            history[1].plan.as_ref().unwrap().steps[2]
                .evidence
                .as_deref(),
            Some("PRIVATE-NOTE")
        );
        reopened.steps[2].evidence = Some("Checked every row twice".into());
        assert!(save(2, reopened).is_ok());
    }

    #[test]
    fn open_steps_cannot_reuse_old_notes_when_completing_changed_work() {
        let mut old = draft();
        old.steps[0].completed = false;
        old.steps[0].evidence = Some("Prior note".into());
        let mut changed = old.clone();
        changed.steps[0].completed = true;
        changed.steps[0].title = "Review revised output".into();
        changed.steps[0].evidence = Some(" Prior note ".into());
        assert!(revise(&old, &mut changed).is_err());
        changed.steps[0].evidence = Some("Reviewed revised output".into());
        assert!(revise(&old, &mut changed).is_ok());
        old.steps[0].evidence = None;
        changed.steps[0].evidence = None;
        assert!(revise(&old, &mut changed).is_ok());
    }

    #[test]
    fn private_notes_never_enter_summaries_search_or_continuations() {
        let f = fixture();
        let source = f.store.thread(&f.thread).unwrap();
        let saved = f
            .store
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision: 0,
                    plan: Some(draft()),
                },
            )
            .unwrap();
        let summaries = f.store.project_session_plans(&source.project_id).unwrap();
        assert!(!summaries.is_empty());
        let matches = f
            .store
            .search_plan_steps(
                &source.project_id,
                &SessionPlanStepSearch {
                    query: "Review".into(),
                    selection: None,
                },
            )
            .unwrap();
        assert_eq!(matches.matches.len(), 4);
        assert!(
            !json!([summaries, matches])
                .to_string()
                .contains("PRIVATE-NOTE")
        );
        let link = f
            .store
            .continue_session_plan(
                &source,
                &ContinueSessionPlan {
                    expected_revision: 1,
                    plan_id: saved.plan.as_ref().unwrap().id.clone(),
                },
            )
            .unwrap();
        let copy = f
            .store
            .session_plan(&link.target_thread_id)
            .unwrap()
            .plan
            .unwrap();
        assert!(copy.steps.iter().all(|step| step.evidence.is_none()));
        assert_eq!(
            copy.steps[2].acceptance.as_deref(),
            Some("Check every line")
        );
        assert_eq!(
            copy.steps
                .iter()
                .map(|step| step.completed)
                .collect::<Vec<_>>(),
            [false, false, false, true]
        );
        assert_eq!(f.store.session_plan(&f.thread).unwrap(), saved);
    }

    #[test]
    fn toggling_completed_reconciles_existing_step_status() {
        let f = fixture();
        let save = |expected_revision, plan| {
            f.store.update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision,
                    plan: Some(plan),
                },
            )
        };
        let initial = SessionPlan {
            id: String::new(),
            title: "Bot synced plan".into(),
            markdown: String::new(),
            constraints: String::new(),
            steps: vec![SessionPlanStep {
                id: "s1".into(),
                title: "Implement fix".into(),
                completed: false,
                owner_bot: Some("builder".into()),
                status: Some("in_progress".into()),
                ..Default::default()
            }],
        };
        let mut plan = save(0, initial).unwrap().plan.unwrap();
        // Human checks the box in the UI without touching `status`.
        plan.steps[0].completed = true;
        let mut checked = save(1, plan).unwrap().plan.unwrap();
        assert!(checked.steps[0].completed);
        assert_eq!(checked.steps[0].status.as_deref(), Some("completed"));
        assert_eq!(checked.steps[0].owner_bot.as_deref(), Some("builder"));

        // Human unchecks the box in the UI without touching `status`.
        checked.steps[0].completed = false;
        let unchecked = save(2, checked).unwrap().plan.unwrap();
        assert!(!unchecked.steps[0].completed);
        assert_eq!(unchecked.steps[0].status.as_deref(), Some("pending"));
        assert_eq!(unchecked.steps[0].owner_bot.as_deref(), Some("builder"));
    }
}
