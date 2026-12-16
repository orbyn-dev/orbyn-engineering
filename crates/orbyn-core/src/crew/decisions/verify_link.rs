//! Bridges explicitly keyed, code-decided `crew/verify` gates to
//! `crew_decision_evidence` for the exact tested commit SHA.

use std::collections::HashSet;

use orbyn_contracts::{CheckKind, CheckOutcome, CrewCheck, DecisionEvidenceCheckKind, ResultCheck};

use crate::app::Core;
use crate::crew::verify::Judgement;
use crate::store::CrewTask;

impl Core {
    // Review approval attests the whole batch without naming decision versions.
    pub(in crate::crew) fn record_review_only(
        &self,
        lead: &str,
        proof: crate::crew::channel_runner::VerifiedReview,
    ) -> std::result::Result<(), String> {
        self.crew
            .channels
            .record_verified_review(lead, proof)
            .map_err(|err| err.public_message())?;
        Ok(())
    }

    pub(crate) fn store_and_link_gate(
        &self,
        task: &CrewTask,
        gate: orbyn_contracts::Gate,
        verdict: Option<&Judgement>,
    ) -> std::result::Result<(), orbyn_contracts::CrewError> {
        let gate_id = gate.id.as_str().to_owned();
        self.store
            .add_crew_object(&task.id, &orbyn_contracts::CrewObject::Gate(gate))
            .map_err(|e| {
                orbyn_contracts::CrewError::new(
                    orbyn_contracts::ErrorCode::InvalidObject,
                    e.public_message(),
                )
            })?;
        if let Some(verdict) = verdict {
            self.link_gate_decision_evidence(task, &gate_id, verdict);
        }
        Ok(())
    }

    pub(crate) fn link_gate_decision_evidence(
        &self,
        task: &CrewTask,
        gate_id: &str,
        verdict: &Judgement,
    ) {
        let Ok(Some(project_id)) = self.store.crew_project_of_task(&task.id) else {
            return;
        };
        self.link_skill_checks(&project_id, task, verdict);
        let Ok(Some(key)) = self.store.crew_answer_key(&task.id) else {
            return;
        };
        if key.brief.as_str() != task.id {
            return;
        }
        let uri = format!("crew://task/{}/gate/{gate_id}", task.id);
        for check in &key.checks {
            let Some((version, passed)) = bound_test(check, &key.checks, &verdict.checks) else {
                continue;
            };
            if let Err(error) = self.record_verification_decision_evidence(
                &project_id,
                &[version.to_owned()],
                check.id.as_str(),
                DecisionEvidenceCheckKind::ProjectTest,
                verdict.commit.as_str(),
                passed,
                Some(&uri),
            ) {
                tracing::debug!(%error, task_id = %task.id, "could not link decision test");
            }
        }
    }
}

// A path match is planning context only. The protected answer key must name the
// immutable version before execution. Neither a generic gate nor a review does.
fn bound_test<'a>(
    check: &'a CrewCheck,
    key: &[CrewCheck],
    results: &[ResultCheck],
) -> Option<(&'a str, bool)> {
    let version = check.id.as_str().strip_prefix("decision-")?;
    if version.is_empty()
        || check.kind != CheckKind::Test
        || key.iter().filter(|c| c.id == check.id).count() != 1
    {
        return None;
    }
    let mut matches = results.iter().filter(|r| r.check == check.id);
    let outcome = matches.next()?.outcome;
    if matches.next().is_some() {
        return None;
    }
    match outcome {
        CheckOutcome::Pass => Some((version, true)),
        CheckOutcome::Fail => Some((version, false)),
        _ => None,
    }
}

/// Stable identifiers and reviewed descriptions for trusted answer-key authors.
/// The worker receives guidance only and never sees the protected answer key.
pub fn skill_verification_checks(name: &str) -> Vec<(String, &'static str)> {
    crate::crew::skills::lookup_skill(name)
        .into_iter()
        .flat_map(|spec| spec.obligations.iter().copied().enumerate())
        .map(|(i, text)| (format!("skill-{name}-{}", i + 1), text))
        .collect()
}

pub(super) fn obligation_ids(name: &str) -> Vec<String> {
    skill_verification_checks(name)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

fn skill_result(
    ids: &[String],
    checks: &[orbyn_contracts::ResultCheck],
) -> orbyn_contracts::SkillSatisfiedState {
    use orbyn_contracts::{CheckOutcome, SkillSatisfiedState};
    let mut complete = !ids.is_empty();
    for id in ids {
        let mut matches = checks.iter().filter(|check| check.check.as_str() == id);
        let Some(check) = matches.next() else {
            complete = false;
            continue;
        };
        if matches.next().is_some() {
            return SkillSatisfiedState::Unknown;
        }
        match check.outcome {
            CheckOutcome::Fail => return SkillSatisfiedState::Failed,
            CheckOutcome::Pass => {}
            _ => complete = false,
        }
    }
    if complete {
        SkillSatisfiedState::Verified
    } else {
        SkillSatisfiedState::Unknown
    }
}

impl Core {
    fn link_skill_checks(&self, project: &str, task: &CrewTask, verdict: &Judgement) {
        let Ok(Some(binding)) = self.store.crew_run(&task.id) else {
            return;
        };
        let Some(run) = binding.last_report_run else {
            return;
        };
        let Ok(reads) = self.run_skill_reads(&run) else {
            return;
        };
        let mut seen = HashSet::new();
        for entry in &reads {
            if entry.project_id != project
                || entry.obligations.is_empty()
                || !seen.insert(&entry.skill_name)
                || reads.iter().any(|other| {
                    other.skill_name == entry.skill_name
                        && (other.skill_revision != entry.skill_revision
                            || other.obligations != entry.obligations)
                })
            {
                continue;
            }
            let state = skill_result(&entry.obligations, &verdict.checks);
            if let Err(error) =
                self.record_skill_obligation_verdict(&run, project, &entry.skill_name, state)
            {
                tracing::debug!(%error, "could not link keyed skill checks");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::SkillSatisfiedState;

    #[test]
    fn decision_requires_a_unique_versioned_test_and_conclusive_result() {
        use orbyn_contracts::{CrewHash, CrewId, CrewShortText};

        let check = CrewCheck {
            id: CrewId::new("decision-v1").unwrap(),
            kind: CheckKind::Test,
            params: serde_json::json!({"run": "test"}),
            proves: CrewShortText::new("Version one").unwrap(),
            does_not_prove: None,
        };
        let mut result = ResultCheck {
            check: check.id.clone(),
            evidence: CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
            outcome: CheckOutcome::Pass,
        };
        let bound = |r: &ResultCheck| {
            bound_test(
                &check,
                std::slice::from_ref(&check),
                std::slice::from_ref(r),
            )
        };
        assert_eq!(bound(&result), Some(("v1", true)));
        result.outcome = CheckOutcome::Fail;
        assert_eq!(bound(&result), Some(("v1", false)));
        let duplicate = [result.clone(), result.clone()];
        let key = std::slice::from_ref(&check);
        assert_eq!(bound_test(&check, key, &duplicate), None);
        result.outcome = CheckOutcome::Error;
        assert_eq!(bound(&result), None);
        result.outcome = CheckOutcome::Pass;
        result.check = CrewId::new("decision-v2").unwrap();
        assert_eq!(bound(&result), None);
        result.check = CrewId::new("lint").unwrap();
        assert_eq!(bound(&result), None);
    }

    #[test]
    fn empty_and_missing_checks_never_prove_a_skill() {
        let ids = obligation_ids("how");
        assert!(!ids.is_empty());
        assert_eq!(skill_result(&ids, &[]), SkillSatisfiedState::Unknown);
        assert_eq!(skill_result(&[], &[]), SkillSatisfiedState::Unknown);
        assert!(obligation_ids("unknown-skill").is_empty());
    }

    #[test]
    fn a_generic_pass_or_partial_evidence_cannot_verify_an_obligation() {
        use orbyn_contracts::{CheckOutcome, CrewHash, CrewId, ResultCheck};

        let check = |id: &str, outcome| ResultCheck {
            check: CrewId::new(id.to_owned()).unwrap(),
            evidence: CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
            outcome,
        };
        let ids = vec!["one".to_owned(), "two".to_owned()];
        let mut checks = vec![check("generic", CheckOutcome::Pass)];
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Unknown);
        checks.push(check("one", CheckOutcome::Pass));
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Unknown);
        checks.push(check("two", CheckOutcome::Pass));
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Verified);
        checks[2].outcome = CheckOutcome::Fail;
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Failed);
    }
}
