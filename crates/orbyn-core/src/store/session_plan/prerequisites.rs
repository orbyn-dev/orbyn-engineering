//! Stable IDs on disk, compact one-based step numbers at dispatch.
use std::collections::{HashMap, HashSet};

use orbyn_contracts::SessionPlan;

use crate::error::{CoreError, Result};

const MAX_STEPS: usize = 100;

/// Retained steps from older clients must not silently lose their prerequisites.
/// An explicit empty list removes the last edge.
pub(super) fn preserve_omitted(old: &SessionPlan, next: &mut SessionPlan) {
    // Validation rejects oversized updates before they can be saved.
    if next.steps.len() > MAX_STEPS {
        return;
    }
    for step in &mut next.steps {
        if step.depends_on.is_none()
            && let Some(previous) = old.steps.iter().find(|item| item.id == step.id)
            && previous
                .depends_on
                .as_ref()
                .is_some_and(|ids| !ids.is_empty())
        {
            step.depends_on.clone_from(&previous.depends_on);
        }
    }
}

/// Validate before accepting a revision or using it as an assignment or prompt.
/// The ordering of the checklist is independent of the prerequisite graph.
pub(crate) fn session_plan_prerequisites(plan: &SessionPlan) -> Result<Vec<Vec<usize>>> {
    if plan.steps.len() > MAX_STEPS {
        return Err(CoreError::Invalid("Use up to 100 plan steps.".into()));
    }
    super::acceptance::validate(plan)?;
    let mut ids = HashMap::new();
    for (index, step) in plan.steps.iter().enumerate() {
        if step.id.trim().is_empty()
            || step.id.chars().count() > 64
            || ids.insert(step.id.as_str(), index).is_some()
        {
            return Err(CoreError::Invalid(
                "Use unique step IDs of 1 to 64 characters.".into(),
            ));
        }
        if step.title.trim().is_empty() || step.title.chars().count() > 300 {
            return Err(CoreError::Invalid(
                "Use a step title of 1 to 300 characters.".into(),
            ));
        }
    }
    let mut rows = Vec::with_capacity(plan.steps.len());
    let mut waiting = vec![0usize; plan.steps.len()];
    let mut dependents = vec![Vec::new(); plan.steps.len()];
    let mut ready = Vec::new();
    for (index, step) in plan.steps.iter().enumerate() {
        let required = step.depends_on.as_deref().unwrap_or_default();
        if required.len() >= MAX_STEPS {
            return Err(CoreError::Invalid(
                "Use up to 99 prerequisites per step.".into(),
            ));
        }
        let mut seen = HashSet::new();
        let mut row = Vec::with_capacity(required.len());
        for id in required {
            let Some(&target) = ids.get(id.as_str()) else {
                return Err(CoreError::Invalid(
                    "Select prerequisites from the current plan.".into(),
                ));
            };
            if target == index || !seen.insert(target) {
                return Err(CoreError::Invalid(
                    "Each prerequisite must be a distinct, different step.".into(),
                ));
            }
            if step.completed && !plan.steps[target].completed {
                return Err(CoreError::Invalid(
                    "A completed step must have all its prerequisites complete.".into(),
                ));
            }
            row.push(target + 1);
            dependents[target].push(index);
        }
        waiting[index] = row.len();
        if row.is_empty() {
            ready.push(index);
        }
        rows.push(row);
    }
    let mut visited = 0;
    while let Some(index) = ready.pop() {
        visited += 1;
        for &next in &dependents[index] {
            waiting[next] -= 1;
            if waiting[next] == 0 {
                ready.push(next);
            }
        }
    }
    if visited != plan.steps.len() {
        return Err(CoreError::Invalid(
            "Remove the circular prerequisites from the plan.".into(),
        ));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::fixture;
    use orbyn_contracts::{ContinueSessionPlan, SessionPlanStep, UpdateSessionPlan};
    use serde_json::json;

    fn step(id: &str, dependencies: &[&str], completed: bool) -> SessionPlanStep {
        SessionPlanStep {
            id: id.into(),
            title: format!("Check {id}"),
            completed,
            acceptance: None,
            evidence: None,
            depends_on: Some(dependencies.iter().map(|id| (*id).into()).collect()),
        }
    }

    fn graph(steps: Vec<SessionPlanStep>) -> SessionPlan {
        SessionPlan {
            id: String::new(),
            title: "Release".into(),
            markdown: String::new(),
            constraints: String::new(),
            steps,
        }
    }

    #[test]
    fn prerequisites_allow_forward_references_and_reject_invalid_or_inconsistent_graphs() {
        let valid = graph(vec![
            step("publish", &["test", "review"], false),
            step("test", &["build"], false),
            step("review", &["build"], true),
            step("build", &[], true),
        ]);
        assert_eq!(
            session_plan_prerequisites(&valid).unwrap(),
            vec![vec![2, 3], vec![4], vec![4], vec![]]
        );
        for (index, replacement) in [
            (0, step("publish", &["missing"], false)),
            (0, step("publish", &["publish"], false)),
            (0, step("publish", &["review", "review"], false)),
            (0, step("publish", &["test"], true)),
            (1, step("test", &["publish"], false)),
            (3, step("build", &[], false)),
        ] {
            let mut invalid = valid.clone();
            invalid.steps[index] = replacement;
            assert!(matches!(
                session_plan_prerequisites(&invalid),
                Err(CoreError::Invalid(_))
            ));
        }
        let cycle = graph(vec![
            step("a", &["b"], true),
            step("b", &["c"], true),
            step("c", &["a"], true),
        ]);
        assert!(session_plan_prerequisites(&cycle).is_err());
    }

    #[test]
    fn the_maximum_dag_keeps_every_edge_within_the_adapter_budget() {
        let ids: Vec<_> = (0..100).map(|index| format!("{index:064}")).collect();
        let plan = graph(
            ids.iter()
                .enumerate()
                .map(|(index, id)| {
                    let mut row = step(id, &[], false);
                    row.depends_on = Some(ids[index + 1..].to_vec());
                    row
                })
                .collect(),
        );
        let rows = session_plan_prerequisites(&plan).unwrap();
        assert_eq!(rows.iter().map(Vec::len).sum::<usize>(), 4950);
        assert!(serde_json::to_vec(&rows).unwrap().len() <= 20 * 1024);
        let mut invalid = plan;
        invalid.steps[0].depends_on = Some(ids);
        assert!(session_plan_prerequisites(&invalid).is_err());
    }

    #[test]
    fn omitted_edges_survive_legacy_writes_and_continuation_until_explicitly_cleared() {
        let f = fixture();
        let store = &f.store;
        let legacy: SessionPlanStep = serde_json::from_value(json!({
            "id":"b","title":"Check b","completed":false
        }))
        .unwrap();
        assert!(legacy.depends_on.is_none());
        assert!(
            serde_json::to_value(&legacy)
                .unwrap()
                .get("depends_on")
                .is_none()
        );
        let save = |expected_revision, plan| {
            store.update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision,
                    plan: Some(plan),
                },
            )
        };
        let initial = save(
            0,
            graph(vec![step("a", &[], false), step("b", &["a"], false)]),
        )
        .unwrap();
        let mut old_client = initial.plan.unwrap();
        old_client.steps[1] = legacy;
        old_client.steps[1].completed = true;
        assert!(matches!(
            save(1, old_client.clone()),
            Err(CoreError::Invalid(_))
        ));
        assert_eq!(store.session_plan_history(&f.thread).unwrap().len(), 1);
        old_client.steps[1].completed = false;
        old_client.steps.reverse();
        let mut retained = save(1, old_client).unwrap().plan.unwrap();
        assert_eq!(retained.steps[0].depends_on, Some(vec!["a".into()]));
        let source = store.thread(&f.thread).unwrap();
        let link = store
            .continue_session_plan(
                &source,
                &ContinueSessionPlan {
                    plan_id: retained.id.clone(),
                    expected_revision: 2,
                },
            )
            .unwrap();
        let target = store
            .session_plan(&link.target_thread_id)
            .unwrap()
            .plan
            .unwrap();
        assert_ne!(target.id, retained.id);
        assert_eq!(target.steps, retained.steps);
        retained.steps[0].depends_on = Some(vec![]);
        retained.steps[0].completed = true;
        let cleared = save(2, retained).unwrap().plan.unwrap();
        assert_eq!(cleared.steps[0].depends_on, Some(vec![]));
    }
}
