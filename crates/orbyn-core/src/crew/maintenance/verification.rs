//! Consume only the verifier's committed, clean-checkout judgement. A feature
//! with several checks cannot be restored by an unrelated or partial run.
use orbyn_contracts::{CheckOutcome, FeatureHealthState, ResultCheck};

use crate::app::Core;
use crate::crew::verify::Judgement;
use crate::error::Result;

fn bound_result<'a>(
    required: &[String],
    checks: &'a [ResultCheck],
    passed: bool,
) -> Option<&'a ResultCheck> {
    let mut first = None;
    let mut complete = passed;
    for id in required {
        match checks.iter().find(|item| item.check.as_str() == id) {
            Some(item) if item.outcome == CheckOutcome::Fail => return Some(item),
            Some(item) if item.outcome == CheckOutcome::Pass => {
                first.get_or_insert(item);
            }
            _ => complete = false,
        }
    }
    first.filter(|_| complete)
}

impl Core {
    pub(in crate::crew) fn apply_feature_checks(
        &self,
        task_id: &str,
        judgement: &Judgement,
    ) -> Result<()> {
        let Some(project) = self.store.crew_project_of_task(task_id)? else {
            return Ok(());
        };
        let Some(brief) = self.store.crew_brief(task_id)? else {
            return Ok(());
        };
        let revision = judgement.commit.as_str();
        for feature in self.store.list_crew_feature_health(&project)? {
            if !feature.watcher_enabled || feature.bound_check_ids.is_empty() {
                continue;
            }
            // Check labels can recur across unrelated tasks. Require scope overlap too.
            if !feature.bound_paths.iter().any(|path| {
                brief
                    .files
                    .iter()
                    .any(|file| super::path_matches(path, file.path.parts().0))
            }) {
                continue;
            }
            let may_restore = judgement.passed()
                && matches!(
                    feature.health_state,
                    FeatureHealthState::AtRisk | FeatureHealthState::Invalidated
                );
            let Some(evidence) =
                bound_result(&feature.bound_check_ids, &judgement.checks, may_restore)
            else {
                continue;
            };
            let failed = evidence.outcome == CheckOutcome::Fail;
            let uri = format!("crew-evidence://{task_id}/{}", evidence.evidence.as_str());
            let updated = self.record_feature_revalidation(
                &project,
                &feature.id,
                revision,
                !failed,
                Some(&uri),
            )?;
            if failed && updated.watcher_enabled && updated.repair_attempts_for_rev == 0 {
                // Reserve a proposal only. No agent starts without a separate approval.
                self.request_bounded_repair(&project, &feature.id, revision)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{CrewHash, CrewId};

    #[test]
    fn feature_proof_requires_all_bound_checks_and_a_passing_gate() {
        let check = |id: &str, outcome| ResultCheck {
            check: CrewId::new(id).unwrap(),
            evidence: CrewHash::new(format!("sha256:{}", "a".repeat(64))).unwrap(),
            outcome,
        };
        let ids = vec!["auth".to_owned(), "session".to_owned()];
        let mut results = vec![check("auth", CheckOutcome::Pass)];
        assert!(bound_result(&ids, &results, true).is_none());
        results.push(check("session", CheckOutcome::Skipped));
        assert!(bound_result(&ids, &results, true).is_none());
        results[1].outcome = CheckOutcome::Pass;
        assert!(bound_result(&ids, &results, false).is_none());
        assert!(bound_result(&ids, &results, true).is_some());
        results[1].outcome = CheckOutcome::Fail;
        assert_eq!(
            bound_result(&ids, &results, false).unwrap().check.as_str(),
            "session"
        );
    }
}
