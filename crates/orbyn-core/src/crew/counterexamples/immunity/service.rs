//! Project-scoped Bug Immunity Core service methods: list, person-owned rule decisions,
//! bounded provisional/permanent evaluation, and cancellation.

use orbyn_contracts::{
    ImmunityComponentCapability, ImmunityEffectivenessView, ImmunityEvaluationReport,
    ImmunityEvaluationRequest, ImmunityOwnerSlot, ImmunityProjectView, ImmunityRuleDecisionAction,
    ImmunityRuleDecisionRequest, ImmunityRulePattern, ImmunityRuleRecord, ImmunityRuleState,
    ImmunityStepOp, ImmunityTransferStep, ImmunityVerdict,
};
use tokio::sync::watch;

use super::{
    ComponentCapability, EffectivenessLedger, ImmunityBenchmarkVerdict, ImmunityError,
    ImmunityRule, ImmunityRunReport, ImmunityTargetEvaluator, OwnerSlot, RulePattern, RuleState,
    StepOp, TransferStep,
};
use crate::app::Core;
use crate::crew::counterexamples::CounterexamplesRuntime;
use crate::crew::counterexamples::scenario::safe_text;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

const DECISION_REASON_MAX: usize = 500;
const RUN_ID_MAX: usize = 64;

fn inv(err: ImmunityError) -> CoreError {
    CoreError::Invalid(err.to_string())
}

fn validate_id(field: &str, value: &str) -> Result<String> {
    let valid = !value.is_empty()
        && value.chars().count() <= RUN_ID_MAX
        && !value.chars().any(char::is_control)
        && !value.starts_with('.')
        && !value.ends_with('.')
        && !value.contains("..")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !valid {
        return Err(CoreError::Invalid(format!("Invalid {field}.")));
    }
    Ok(value.to_owned())
}

pub(super) fn to_wire_effectiveness(ledger: &EffectivenessLedger) -> ImmunityEffectivenessView {
    ImmunityEffectivenessView {
        true_positives: ledger.true_positives,
        false_positives: ledger.false_positives,
        controls_passed: ledger.controls_passed,
        controls_failed: ledger.controls_failed,
        false_positive_rate_permille: ledger.false_positive_rate_permille(),
        needs_review: ledger.needs_review(),
        recommend_retire: ledger.recommend_retire(),
    }
}

fn to_engine_effectiveness(view: &ImmunityEffectivenessView) -> EffectivenessLedger {
    EffectivenessLedger {
        true_positives: view.true_positives,
        false_positives: view.false_positives,
        controls_passed: view.controls_passed,
        controls_failed: view.controls_failed,
    }
}

fn to_wire_state(state: RuleState) -> ImmunityRuleState {
    match state {
        RuleState::Proposed => ImmunityRuleState::Proposed,
        RuleState::Active => ImmunityRuleState::Active,
        RuleState::Rejected => ImmunityRuleState::Rejected,
        RuleState::Retired => ImmunityRuleState::Retired,
    }
}

fn to_engine_state(state: ImmunityRuleState) -> RuleState {
    match state {
        ImmunityRuleState::Proposed => RuleState::Proposed,
        ImmunityRuleState::Active => RuleState::Active,
        ImmunityRuleState::Rejected => RuleState::Rejected,
        ImmunityRuleState::Retired => RuleState::Retired,
    }
}

fn to_wire_pattern(pattern: RulePattern) -> ImmunityRulePattern {
    match pattern {
        RulePattern::OwnershipHandoff => ImmunityRulePattern::OwnershipHandoff,
    }
}

fn to_engine_pattern(pattern: ImmunityRulePattern) -> RulePattern {
    match pattern {
        ImmunityRulePattern::OwnershipHandoff => RulePattern::OwnershipHandoff,
    }
}

fn to_wire_verdict(verdict: ImmunityBenchmarkVerdict) -> ImmunityVerdict {
    match verdict {
        ImmunityBenchmarkVerdict::FailureReproducedTwice => ImmunityVerdict::FailureReproducedTwice,
        ImmunityBenchmarkVerdict::FixVerifiedWithControls => {
            ImmunityVerdict::FixVerifiedWithControls
        }
        ImmunityBenchmarkVerdict::FalseAlarmDetected => ImmunityVerdict::FalseAlarmDetected,
        ImmunityBenchmarkVerdict::Cancelled => ImmunityVerdict::Cancelled,
        ImmunityBenchmarkVerdict::Inconclusive => ImmunityVerdict::Inconclusive,
    }
}

fn to_wire_step(step: &TransferStep) -> ImmunityTransferStep {
    ImmunityTransferStep {
        kind: match step.kind {
            StepOp::StartWork => ImmunityStepOp::StartWork,
            StepOp::TransferOwnership => ImmunityStepOp::TransferOwnership,
            StepOp::DeliverCompletion => ImmunityStepOp::DeliverCompletion,
            StepOp::Probe => ImmunityStepOp::Probe,
        },
        op: step.op.clone(),
        owner: match step.owner {
            OwnerSlot::Initial => ImmunityOwnerSlot::Initial,
            OwnerSlot::Current => ImmunityOwnerSlot::Current,
        },
        hold_ms: step.hold_ms,
    }
}

fn to_engine_capability(cap: &ImmunityComponentCapability) -> Result<ComponentCapability> {
    let out = ComponentCapability {
        component_id: cap.component_id.clone(),
        owner_token_kind: cap.owner_token_kind.clone(),
        start_op: cap.start_op.clone(),
        transfer_op: cap.transfer_op.clone(),
        complete_op: cap.complete_op.clone(),
        state_probe_op: cap.state_probe_op.clone(),
    };
    out.validate().map_err(inv)?;
    Ok(out)
}

fn to_engine_rule(record: &ImmunityRuleRecord) -> Result<ImmunityRule> {
    let rule = ImmunityRule {
        id: record.id.clone(),
        title: record.title.clone(),
        source_component: record.source_component.clone(),
        source_revision: record.source_revision.clone(),
        pattern: to_engine_pattern(record.pattern),
        state: to_engine_state(record.state),
        effectiveness: to_engine_effectiveness(&record.effectiveness),
        digest: record.digest.clone(),
    };
    rule.validate().map_err(inv)?;
    Ok(rule)
}

fn to_wire_report(
    run_id: String,
    provisional: bool,
    report: ImmunityRunReport,
    effectiveness: &EffectivenessLedger,
) -> ImmunityEvaluationReport {
    ImmunityEvaluationReport {
        run_id,
        rule_id: report.rule_id,
        rule_digest: report.rule_digest,
        source_revision: report.source_revision,
        component_id: report.component_id,
        provisional,
        attack_reproduced_twice: report.attack_reproduced_twice,
        minimized_steps: report
            .minimized_steps
            .map(|steps| steps.iter().map(to_wire_step).collect()),
        positive_control_passed: report.positive_control_passed,
        negative_control_passed: report.negative_control_passed,
        false_positives: report.false_positives,
        cancelled: report.cancelled,
        verdict: to_wire_verdict(report.verdict),
        effectiveness: to_wire_effectiveness(effectiveness),
        evaluated_at: now(),
    }
}

struct CancelGuard<'a>(&'a CounterexamplesRuntime, String);

impl Drop for CancelGuard<'_> {
    fn drop(&mut self) {
        self.0.finish_immunity_cancel(&self.1);
    }
}

impl Core {
    /// Lists project-scoped Bug Immunity rules and bounded evaluation reports.
    pub fn crew_immunity_list(&self, project_id: &str) -> Result<ImmunityProjectView> {
        self.counterexample_access(project_id)?;
        Ok(ImmunityProjectView {
            enabled: true,
            rules: self.store.crew_immunity_rules(project_id)?,
            runs: self.store.crew_immunity_runs(project_id)?,
        })
    }

    /// Registers a `Proposed` Bug Immunity rule for a trusted project. Never activates it.
    pub fn crew_immunity_propose_rule(
        &self,
        project_id: &str,
        rule: ImmunityRule,
    ) -> Result<ImmunityRuleRecord> {
        self.counterexample_access(project_id)?;
        rule.validate().map_err(inv)?;
        if rule.state != RuleState::Proposed {
            return Err(CoreError::Invalid(
                "New Bug Immunity rules must start in proposed state.".into(),
            ));
        }
        let timestamp = now();
        let record = ImmunityRuleRecord {
            id: rule.id,
            project_id: project_id.to_owned(),
            title: rule.title,
            source_component: rule.source_component,
            source_revision: rule.source_revision,
            pattern: to_wire_pattern(rule.pattern),
            state: ImmunityRuleState::Proposed,
            effectiveness: to_wire_effectiveness(&rule.effectiveness),
            digest: rule.digest,
            decision_reason: None,
            created_at: timestamp.clone(),
            updated_at: timestamp,
        };
        self.store
            .crew_immunity_upsert_proposed_rule(project_id, &record)
    }

    /// Enforces person-owned Bug Immunity rule transitions (`Proposed -> Active | Rejected`,
    /// `Active -> Retired`) without touching or auto-promoting provisional runs.
    pub fn crew_immunity_decide_rule(
        &self,
        project_id: &str,
        rule_id: &str,
        request: ImmunityRuleDecisionRequest,
    ) -> Result<ImmunityRuleRecord> {
        self.counterexample_access(project_id)?;
        let rule_id = validate_id("ruleId", rule_id)?;
        let reason = match request.reason {
            Some(raw) => Some(safe_text(
                &self.display_redactor()?.dotted(&raw),
                DECISION_REASON_MAX,
                "the decision reason",
            )?),
            None => None,
        };
        let digest = request.digest;
        let action = request.action;
        self.store
            .crew_immunity_decide_rule(project_id, &rule_id, move |record| {
                if let Some(expected) = digest.as_deref()
                    && record.digest != expected
                {
                    return Err(CoreError::Stale(
                        "The immunity rule changed. Reopen it before deciding.".into(),
                    ));
                }
                let mut rule = to_engine_rule(record)?;
                match action {
                    ImmunityRuleDecisionAction::Accept => rule.accept(),
                    ImmunityRuleDecisionAction::Reject => rule.reject(),
                    ImmunityRuleDecisionAction::Retire => rule.retire(),
                }
                .map_err(inv)?;
                record.state = to_wire_state(rule.state);
                record.decision_reason = reason;
                record.updated_at = now();
                Ok(())
            })
    }

    /// Evaluates a Bug Immunity rule using the configured target evaluator and cancellation slot.
    pub async fn crew_immunity_evaluate(
        &self,
        project_id: &str,
        request: ImmunityEvaluationRequest,
    ) -> Result<ImmunityEvaluationReport> {
        self.counterexample_access(project_id)?;
        let Some(evaluator) = self.crew.counterexamples.immunity_evaluator() else {
            return Err(CoreError::Invalid(
                "No Bug Immunity target evaluator is configured on this device.".into(),
            ));
        };
        let run_id = match request.run_id.as_deref() {
            Some(id) => validate_id("runId", id)?,
            None => new_id(),
        };
        let cancel = self
            .crew
            .counterexamples
            .register_immunity_cancel(&run_id)?;
        let _guard = CancelGuard(&self.crew.counterexamples, run_id.clone());
        self.crew_immunity_evaluate_inner(project_id, &run_id, request, evaluator.as_ref(), cancel)
            .await
    }

    /// Evaluates a Bug Immunity rule against an explicit evaluator and cancellation channel.
    pub async fn crew_immunity_evaluate_with(
        &self,
        project_id: &str,
        request: ImmunityEvaluationRequest,
        evaluator: &dyn ImmunityTargetEvaluator,
        cancel: watch::Receiver<bool>,
    ) -> Result<ImmunityEvaluationReport> {
        self.counterexample_access(project_id)?;
        let run_id = match request.run_id.as_deref() {
            Some(id) => validate_id("runId", id)?,
            None => new_id(),
        };
        self.crew_immunity_evaluate_inner(project_id, &run_id, request, evaluator, cancel)
            .await
    }

    async fn crew_immunity_evaluate_inner(
        &self,
        project_id: &str,
        run_id: &str,
        request: ImmunityEvaluationRequest,
        evaluator: &dyn ImmunityTargetEvaluator,
        cancel: watch::Receiver<bool>,
    ) -> Result<ImmunityEvaluationReport> {
        let rule_id = validate_id("ruleId", &request.rule_id)?;
        let record = self.store.crew_immunity_rule(project_id, &rule_id)?;
        let provisional = request
            .provisional
            .unwrap_or(record.state != ImmunityRuleState::Active);
        if !provisional && record.state != ImmunityRuleState::Active {
            return Err(CoreError::Invalid(
                "Only active Bug Immunity rules can run non-provisional evaluations.".into(),
            ));
        }
        let mut rule = to_engine_rule(&record)?;
        // Evaluate with a fresh per-run ledger so `rule.effectiveness` holds this run's delta,
        // which is accumulated atomically into the stored rule inside `self.store.commit`.
        rule.effectiveness = EffectivenessLedger::default();
        let capability = to_engine_capability(&request.target)?;
        let run_report = self
            .run_bug_immunity_transfer_at(
                project_id,
                &mut rule,
                &capability,
                request.target_revision.as_deref(),
                evaluator,
                cancel,
            )
            .await?;
        let report = to_wire_report(
            run_id.to_owned(),
            provisional,
            run_report,
            &rule.effectiveness,
        );
        let effectiveness_delta =
            (!provisional && !report.cancelled).then_some(report.effectiveness);
        self.store
            .crew_immunity_record_evaluation(project_id, &report, effectiveness_delta)?;
        Ok(report)
    }

    /// Signals a live Bug Immunity evaluation run to cancel.
    pub fn cancel_immunity_run(&self, run_id: &str) -> bool {
        self.crew.counterexamples.cancel_immunity(run_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Test-only evaluator injection for deterministic Core and HTTP route tests.
    pub fn set_immunity_evaluator_for_test(
        &self,
        evaluator: Option<std::sync::Arc<dyn ImmunityTargetEvaluator>>,
    ) {
        self.crew.counterexamples.set_immunity_evaluator(evaluator);
    }
}
