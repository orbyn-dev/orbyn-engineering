//! Person answers: validate eligibility, build the binding rule for a chosen behavior and
//! record the answer atomically with the comparison.
//!
//! Only choosing fix 1 or fix 2 records a project decision. Accept both, decide later and dismiss
//! record no policy. A stale comparison cannot be chosen; deciding later and dismissing remain
//! available and still record no policy.

use orbyn_contracts::{
    ComparisonAnswer, ComparisonChoice, ComparisonDecideRequest, ComparisonDecisionOutcome,
    ComparisonFrame, ComparisonState, CounterexampleComparison, CounterexampleComparisonView,
    CrewDecisionScopeInput, DecisionScopeKind, DecisionSourceKind, RecordDecisionRequest,
    ScenarioItem,
};

use super::support;
use crate::app::Core;
use crate::crew::decisions::{
    MAX_RATIONALE_CHARS, MAX_RULE_CHARS, MAX_TITLE_CHARS, validate_list, validate_safe_text,
    validate_scopes,
};
use crate::error::{CoreError, Result};
use crate::store::ComparisonRuleWrite;
use crate::util::now;

fn action_for(choice: ComparisonChoice) -> &'static str {
    match choice {
        ComparisonChoice::ChooseFix1 | ComparisonChoice::ChooseFix2 => "comparison.choose",
        ComparisonChoice::AcceptBoth => "comparison.accept-both",
        ComparisonChoice::DecideLater => "comparison.defer",
        ComparisonChoice::Dismiss => "comparison.dismiss",
    }
}

fn state_for(choice: ComparisonChoice) -> ComparisonState {
    match choice {
        ComparisonChoice::ChooseFix1 | ComparisonChoice::ChooseFix2 => ComparisonState::Decided,
        ComparisonChoice::AcceptBoth => ComparisonState::AcceptedBoth,
        ComparisonChoice::DecideLater => ComparisonState::Deferred,
        ComparisonChoice::Dismiss => ComparisonState::Dismissed,
    }
}

fn label_of(items: &[ScenarioItem], key: &Option<String>) -> Option<String> {
    key.as_deref().map(|key| support::label_for(items, key))
}

/// One deterministic behavior sentence derived from a recorded visible frame.
fn describe_behavior(frame: &ComparisonFrame, items: &[ScenarioItem]) -> String {
    let detail = label_of(items, &frame.detail);
    let body = label_of(items, &frame.body);
    let actions: Vec<String> = frame
        .actions
        .iter()
        .map(|key| support::label_for(items, key))
        .collect();
    if frame.loading {
        if detail.is_none() && body.is_none() && actions.is_empty() {
            return "the panel stays blank until the selected item arrives".to_owned();
        }
        if let Some(shown) = detail.as_deref()
            && body.as_deref() == Some(shown)
            && actions.is_empty()
        {
            return format!(
                "{shown} stays visible with its own label and no enabled actions until the selected item arrives"
            );
        }
    } else if let (Some(shown), Some(body_label)) = (detail.as_deref(), body.as_deref())
        && shown == body_label
    {
        if actions.is_empty() {
            return format!("{shown} is shown with no enabled actions");
        }
        return format!("{shown} is shown with its actions enabled");
    }
    let selected = label_of(items, &frame.selected).unwrap_or_else(|| "nothing".to_owned());
    let shown = detail.unwrap_or_else(|| "nothing".to_owned());
    let body = body.unwrap_or_else(|| "nothing".to_owned());
    format!(
        "the selected row is {selected}, the detail heading names {shown} and the body belongs to {body}"
    )
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

impl Core {
    /// Applies the person decision route's safety and redaction checks before a chosen behavior
    /// is written in the comparison's answer transaction. Mirrors `crew_record_decision`.
    fn validated_comparison_rule(
        &self,
        mut req: RecordDecisionRequest,
    ) -> Result<RecordDecisionRequest> {
        let redactor = self.display_redactor()?;
        req.domain = validate_safe_text(&req.domain, 64, false, "domain")?;
        req.setting_key = match req.setting_key {
            Some(key) => Some(validate_safe_text(&key, 120, false, "settingKey")?),
            None => None,
        };
        req.title = redactor.dotted(&validate_safe_text(
            &req.title,
            MAX_TITLE_CHARS,
            false,
            "title",
        )?);
        req.rule_summary = redactor.dotted(&validate_safe_text(
            &req.rule_summary,
            MAX_RULE_CHARS,
            false,
            "ruleSummary",
        )?);
        req.choice_kind = validate_safe_text(&req.choice_kind, 64, false, "choiceKind")?;
        req.rationale = match req.rationale {
            Some(rationale) => Some(redactor.dotted(&validate_safe_text(
                &rationale,
                MAX_RATIONALE_CHARS,
                true,
                "rationale",
            )?)),
            None => None,
        };
        req.assumptions = validate_list(req.assumptions, "assumptions")?;
        req.invalidation_conditions =
            validate_list(req.invalidation_conditions, "invalidationConditions")?;
        req.source_ref_id = match req.source_ref_id {
            Some(id) => Some(validate_safe_text(&id, 128, false, "sourceRefId")?),
            None => None,
        };
        req.origin_revision = match req.origin_revision {
            Some(revision) => Some(validate_safe_text(&revision, 128, false, "originRevision")?),
            None => None,
        };
        req.scopes = validate_scopes(req.scopes)?;
        Ok(req)
    }

    /// Builds and validates the binding project decision for a chosen behavior. The rule is
    /// derived from the recorded paired replay, never from model prose or scenario instructions.
    fn comparison_rule_request(
        &self,
        record: &CounterexampleComparison,
        choice: ComparisonChoice,
    ) -> Result<RecordDecisionRequest> {
        let Some(report) = record.decision.as_ref() else {
            return Err(CoreError::Invalid(
                "The comparison carries no question for a chosen behavior.".into(),
            ));
        };
        let Some(question) = report.question.as_ref() else {
            return Err(CoreError::Invalid(
                "The comparison carries no paired replay for a chosen behavior.".into(),
            ));
        };
        let (first, chosen_label) = match choice {
            ComparisonChoice::ChooseFix1 => (true, question.first.label.clone()),
            ComparisonChoice::ChooseFix2 => (false, question.second.label.clone()),
            _ => {
                return Err(CoreError::Invalid(
                    "Only choosing fix 1 or fix 2 records a project decision.".into(),
                ));
            }
        };
        let at = question.difference.index as usize;
        let difference_frame = if first {
            question.difference.first.as_ref()
        } else {
            question.difference.second.as_ref()
        };
        let frame = difference_frame.or_else(|| {
            let trace = if first {
                &question.first
            } else {
                &question.second
            };
            trace.frames.get(at)
        });
        let target_label = support::label_for(&record.items, &question.target);
        let behavior = match frame {
            Some(frame) => describe_behavior(frame, &record.items),
            None => "the recorded states end before this step".to_owned(),
        };
        let scenario_title = truncate_chars(&record.title, 100);
        let summary = format!(
            "On the {scenario_title} scenario, when {target_label} is selected: {behavior} (chosen behavior: {chosen_label})."
        );
        let rule_summary = truncate_chars(&summary, 400);
        let title = record
            .question
            .clone()
            .unwrap_or_else(|| format!("Which behavior should apply for {target_label}?"));
        let title = truncate_chars(&title, 160);
        let setting_key = format!(
            "counterexample.{}.v{}",
            super::super::fixture_name(record.fixture),
            super::super::fixture_version(record.fixture)
        );
        let mut scopes: Vec<CrewDecisionScopeInput> = Vec::new();
        if let Some(executed) = record.pair_selection.executed.as_ref() {
            for candidate_id in [&executed.a, &executed.b] {
                let Some(candidate) = record.candidates.iter().find(|one| &one.id == candidate_id)
                else {
                    continue;
                };
                for path in &candidate.paths {
                    let behavior_bearing = !matches!(
                        path.as_str(),
                        "Cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock"
                    ) && !path.starts_with("web/src/generated/");
                    if behavior_bearing
                        && scopes.len() < 32
                        && !scopes.iter().any(|one| one.scope_value == *path)
                    {
                        scopes.push(CrewDecisionScopeInput {
                            scope_kind: DecisionScopeKind::RepoPath,
                            scope_value: path.clone(),
                        });
                    }
                }
            }
        }
        let request = RecordDecisionRequest {
            domain: "product_behavior".into(),
            setting_key: Some(setting_key),
            title,
            rule_summary,
            choice_kind: "custom".into(),
            rationale: Some(format!(
                "Chosen by the person from Counterexamples comparison {} on revision {}.",
                record.id, record.revision
            )),
            assumptions: Some(vec![
                "Derived from the recorded paired replay of two valid fixes.".into(),
            ]),
            invalidation_conditions: Some(vec![
                "Replay the comparison when the scenario, fixture or checkout revision changes."
                    .into(),
            ]),
            source_kind: Some(DecisionSourceKind::CounterexampleComparison),
            source_ref_id: Some(record.id.clone()),
            origin_revision: Some(record.revision.clone()),
            scopes: if scopes.is_empty() {
                None
            } else {
                Some(scopes)
            },
        };
        self.validated_comparison_rule(request)
    }

    /// Records a person's answer to a comparison question. A stale digest or an already-answered
    /// comparison is refused; repeating the identical answer is harmless; a stale comparison
    /// blocks choosing but still allows deciding later or dismissing, both recording no policy.
    pub async fn crew_counterexample_decide(
        &self,
        project: &str,
        id: &str,
        body: ComparisonDecideRequest,
    ) -> Result<CounterexampleComparisonView> {
        self.counterexample_access(project)?;
        let record = self.store.counterexample_comparison(project, id)?;
        let reason = match body.reason.as_deref() {
            Some(text) => {
                let cleaned = support::clean_text(self, text, 240, "the reason", true)?;
                if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned)
                }
            }
            None => None,
        };
        if body.digest != record.digest {
            return Err(CoreError::Stale(
                "The comparison changed. Reopen it before answering.".into(),
            ));
        }
        let has_question = record.question.is_some()
            && record
                .decision
                .as_ref()
                .is_some_and(|decision| decision.outcome == ComparisonDecisionOutcome::Needed);
        if record
            .answer
            .as_ref()
            .is_some_and(|existing| existing.choice == body.choice && existing.reason == reason)
        {
            return Ok(self.comparison_view(record).await);
        }
        match record.state {
            ComparisonState::Running => {
                return Err(CoreError::Invalid(
                    "The comparison is still running.".into(),
                ));
            }
            ComparisonState::Decided
            | ComparisonState::AcceptedBoth
            | ComparisonState::Dismissed => {
                return Err(CoreError::Invalid(
                    "This comparison already has your answer.".into(),
                ));
            }
            ComparisonState::NoQuestion | ComparisonState::Inconclusive => {
                return Err(CoreError::Invalid(
                    "No question needs your answer on this comparison.".into(),
                ));
            }
            ComparisonState::AwaitingDecision | ComparisonState::Deferred => {}
        }
        if !has_question {
            return Err(CoreError::Invalid(
                "No question needs your answer on this comparison.".into(),
            ));
        }
        let stale = self.comparison_stale_reason(&record, None).await;
        if let Some(reason) = &stale
            && matches!(
                body.choice,
                ComparisonChoice::ChooseFix1
                    | ComparisonChoice::ChooseFix2
                    | ComparisonChoice::AcceptBoth
            )
        {
            return Err(CoreError::Stale(reason.clone()));
        }
        let rule_request = match body.choice {
            ComparisonChoice::ChooseFix1 | ComparisonChoice::ChooseFix2 => {
                Some(self.comparison_rule_request(&record, body.choice)?)
            }
            _ => None,
        };
        let check_revision = if matches!(
            body.choice,
            ComparisonChoice::ChooseFix1
                | ComparisonChoice::ChooseFix2
                | ComparisonChoice::AcceptBoth
        ) {
            let project = record.project_id.clone();
            let thread = record.thread_id.clone();
            let expected_revision = record.revision.clone();
            Some(move || -> Result<()> {
                // Re-resolve the root and HEAD inside the store transaction: a commit or a
                // thread worktree change between the read check and the answer write must
                // refuse the answer instead of saving a rule from stale evidence.
                let current = self.scenario_revision_blocking(&project, thread.as_deref())?;
                if current != expected_revision {
                    return Err(CoreError::Stale(
                        "The checkout revision changed after this comparison. Replay it before choosing."
                            .into(),
                    ));
                }
                Ok(())
            })
        } else {
            None
        };
        let recheck = check_revision
            .as_ref()
            .map(|check| check as &dyn Fn() -> Result<()>);
        let action = action_for(body.choice);
        let next_state = state_for(body.choice);
        let answer = ComparisonAnswer {
            choice: body.choice,
            reason: reason.clone(),
            decided_at: now(),
            rule_decision_id: None,
            rule_summary: None,
        };
        let change = move |row: &mut CounterexampleComparison| -> Result<()> {
            row.state = next_state;
            row.answer = Some(answer);
            Ok(())
        };
        let saved = match rule_request.as_ref() {
            Some(request) => {
                let check_id = format!("counterexample:{}", record.id);
                let rule = ComparisonRuleWrite {
                    request,
                    check_id: &check_id,
                    tested_revision: &record.revision,
                    config_digest: &record.digest,
                };
                self.store.counterexample_answer_comparison_checked(
                    project,
                    id,
                    &record.digest,
                    action,
                    change,
                    Some(rule),
                    recheck,
                )?
            }
            None => self.store.counterexample_answer_comparison_checked(
                project,
                id,
                &record.digest,
                action,
                change,
                None,
                recheck,
            )?,
        };
        Ok(self.comparison_view(saved).await)
    }
}
