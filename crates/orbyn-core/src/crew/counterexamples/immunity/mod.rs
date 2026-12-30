//! Core Bug Immunity runtime: rule transfer execution, controls, two-run verification, and shrinking.

#[cfg(test)]
mod benchmark_tests;
#[cfg(test)]
mod lifecycle_tests;
mod prod_evaluator;
mod service;
mod trigger;

pub use prod_evaluator::ProcessImmunityTargetEvaluator;
pub use trigger::{ConfirmedFixEvent, FixTriggerPlan, MAX_TRIGGER_TARGETS, evaluate_fix_trigger};

use async_trait::async_trait;
pub use orbyn_crew::counterexamples::immunity::{
    ComponentCapability, EffectivenessLedger, ExecutionTrace, ImmunityError, ImmunityRule,
    OwnerSlot, RulePattern, RuleState, ScheduleKind, ShrinkOutcome, StepOp, Terminal,
    TransferSchedule, TransferStep, TransferVerdict, Violation, evaluate_transfer, shrink_failure,
    transfer_and_plan,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::app::Core;
use crate::error::{CoreError, Result};

/// Trusted project and target revision metadata supplied to [`ImmunityTargetEvaluator`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImmunityTargetContext {
    pub project_root: std::path::PathBuf,
    pub component_id: String,
    pub target_revision: Option<String>,
}

/// Approved target fixture harness executed by [`Core::run_bug_immunity_transfer`].
#[async_trait]
pub trait ImmunityTargetEvaluator: Send + Sync {
    async fn execute(
        &self,
        schedule: &TransferSchedule,
        cancel: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace>;

    async fn execute_with_context(
        &self,
        _ctx: &ImmunityTargetContext,
        schedule: &TransferSchedule,
        cancel: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace> {
        self.execute(schedule, cancel).await
    }
}

/// Overall classification produced by running one Bug Immunity rule on one target component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImmunityBenchmarkVerdict {
    FailureReproducedTwice,
    FixVerifiedWithControls,
    FalseAlarmDetected,
    Cancelled,
    Inconclusive,
}

/// Structured evidence returned by [`Core::run_bug_immunity_transfer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImmunityRunReport {
    pub rule_id: String,
    pub rule_digest: String,
    pub source_revision: String,
    pub component_id: String,
    pub attack_reproduced_twice: bool,
    pub minimized_steps: Option<Vec<TransferStep>>,
    pub positive_control_passed: bool,
    pub negative_control_passed: bool,
    pub false_positives: u32,
    pub cancelled: bool,
    pub verdict: ImmunityBenchmarkVerdict,
}

impl Core {
    /// Transfers a single Bug Immunity rule onto `capability` and evaluates controls and attacks
    /// against `evaluator`, verifying any failure reproduces twice before shrinking.
    pub async fn run_bug_immunity_transfer(
        &self,
        project_id: &str,
        rule: &mut ImmunityRule,
        capability: &ComponentCapability,
        evaluator: &dyn ImmunityTargetEvaluator,
        cancel: watch::Receiver<bool>,
    ) -> Result<ImmunityRunReport> {
        self.run_bug_immunity_transfer_at(project_id, rule, capability, None, evaluator, cancel)
            .await
    }

    pub(crate) async fn run_bug_immunity_transfer_at(
        &self,
        project_id: &str,
        rule: &mut ImmunityRule,
        capability: &ComponentCapability,
        target_revision: Option<&str>,
        evaluator: &dyn ImmunityTargetEvaluator,
        cancel: watch::Receiver<bool>,
    ) -> Result<ImmunityRunReport> {
        use ImmunityBenchmarkVerdict as V;
        use ScheduleKind as K;
        use TransferVerdict as TV;
        self.counterexample_access(project_id)?;
        let project = self.store.project(project_id)?;
        let ctx = ImmunityTargetContext {
            project_root: std::path::PathBuf::from(&project.path),
            component_id: capability.component_id.clone(),
            target_revision: target_revision.map(str::to_owned),
        };
        let inv = |e: ImmunityError| CoreError::Invalid(e.to_string());
        rule.validate().map_err(inv)?;
        capability.validate().map_err(inv)?;
        let schedules = transfer_and_plan(rule, capability).map_err(inv)?;
        let mut rep = ImmunityRunReport {
            rule_id: rule.id.clone(),
            rule_digest: rule.digest.clone(),
            source_revision: rule.source_revision.clone(),
            component_id: capability.component_id.clone(),
            attack_reproduced_twice: false,
            minimized_steps: None,
            positive_control_passed: false,
            negative_control_passed: false,
            false_positives: 0,
            cancelled: false,
            verdict: V::Inconclusive,
        };
        let mut ledger = EffectivenessLedger::default();
        if *cancel.borrow() {
            return Ok(cancelled_report(rep, &ledger));
        }

        let (mut p_seen, mut p_ok, mut n_seen, mut n_ok, mut inc) =
            (false, true, false, true, false);
        for s in schedules
            .iter()
            .filter(|s| s.kind != K::StaleCompletionAttack)
        {
            let Some(tr) = eval_checked(&ctx, s, evaluator, &cancel).await? else {
                return Ok(cancelled_report(rep, &ledger));
            };
            let v = evaluate_transfer(s, &tr);
            record(&mut ledger, rule, &mut rep, s.kind, &v);
            inc |= v == TV::Inconclusive;
            let ok = v == TV::Pass;
            match s.kind {
                K::PositiveControl => (p_seen, p_ok) = (true, p_ok && ok),
                K::NegativeControl => (n_seen, n_ok) = (true, n_ok && ok),
                K::StaleCompletionAttack => {}
            }
        }
        rep.positive_control_passed = p_seen && p_ok;
        rep.negative_control_passed = n_seen && n_ok;
        if ledger.false_positives > 0
            || !rep.positive_control_passed
            || !rep.negative_control_passed
        {
            rep.verdict = if ledger.false_positives > 0 {
                V::FalseAlarmDetected
            } else {
                V::Inconclusive
            };
            return Ok(rep);
        }

        for s in schedules
            .iter()
            .filter(|s| s.kind == K::StaleCompletionAttack)
        {
            let Some(t1) = eval_checked(&ctx, s, evaluator, &cancel).await? else {
                return Ok(cancelled_report(rep, &ledger));
            };
            let v1 = evaluate_transfer(s, &t1);
            let v = if matches!(v1, TV::Fail(_)) {
                let Some(t2) = eval_checked(&ctx, s, evaluator, &cancel).await? else {
                    return Ok(cancelled_report(rep, &ledger));
                };
                match evaluate_transfer(s, &t2) {
                    v2 @ (TV::Fail(_) | TV::FalsePositive) => v2,
                    TV::Pass | TV::Inconclusive => TV::Inconclusive,
                }
            } else {
                v1
            };
            match v {
                TV::Fail(_) => {
                    let Some(out) = shrink_async(&ctx, s, evaluator, cancel.clone()).await? else {
                        return Ok(cancelled_report(rep, &ledger));
                    };
                    record(&mut ledger, rule, &mut rep, s.kind, &v);
                    rep.attack_reproduced_twice = true;
                    rep.minimized_steps = Some(if out.verified {
                        out.schedule.steps
                    } else {
                        s.steps.clone()
                    });
                    rep.verdict = V::FailureReproducedTwice;
                    return Ok(rep);
                }
                _ => {
                    record(&mut ledger, rule, &mut rep, s.kind, &v);
                    if v == TV::FalsePositive {
                        rep.verdict = V::FalseAlarmDetected;
                        return Ok(rep);
                    }
                    inc |= v == TV::Inconclusive;
                }
            }
        }
        rep.verdict = if inc {
            V::Inconclusive
        } else {
            V::FixVerifiedWithControls
        };
        Ok(rep)
    }
}

fn record(
    l: &mut EffectivenessLedger,
    r: &mut ImmunityRule,
    rep: &mut ImmunityRunReport,
    k: ScheduleKind,
    v: &TransferVerdict,
) {
    l.record(k, v);
    r.effectiveness.record(k, v);
    rep.false_positives = l.false_positives;
}

async fn eval_checked(
    ctx: &ImmunityTargetContext,
    s: &TransferSchedule,
    e: &dyn ImmunityTargetEvaluator,
    c: &watch::Receiver<bool>,
) -> Result<Option<ExecutionTrace>> {
    if *c.borrow() {
        return Ok(None);
    }
    match e.execute_with_context(ctx, s, c.clone()).await {
        Ok(tr) => Ok((!*c.borrow()).then_some(tr)),
        Err(_) if *c.borrow() => Ok(None),
        Err(err) => Err(err),
    }
}

fn cancelled_report(mut rep: ImmunityRunReport, l: &EffectivenessLedger) -> ImmunityRunReport {
    (rep.false_positives, rep.cancelled, rep.verdict) =
        (l.false_positives, true, ImmunityBenchmarkVerdict::Cancelled);
    rep
}

pub(super) fn err_trace() -> ExecutionTrace {
    ExecutionTrace {
        terminal: Terminal::FixtureError,
        reported_violation: false,
        events: Vec::new(),
    }
}

async fn shrink_async(
    ctx: &ImmunityTargetContext,
    failing: &TransferSchedule,
    eval: &dyn ImmunityTargetEvaluator,
    cancel: watch::Receiver<bool>,
) -> Result<Option<ShrinkOutcome>> {
    let owned = failing.clone();
    let (tx, mut rx) = mpsc::channel(1);
    let h = std::thread::spawn(move || {
        shrink_failure(&owned, |cand| {
            let (rtx, rrx) = std::sync::mpsc::sync_channel(1);
            if tx.blocking_send((cand.clone(), rtx)).is_err() {
                return err_trace();
            }
            rrx.recv().unwrap_or_else(|_| err_trace())
        })
    });
    let (mut err, mut can) = (None, false);
    while let Some((cand, rtx)) = rx.recv().await {
        match eval_checked(ctx, &cand, eval, &cancel).await {
            Ok(Some(tr)) => drop(rtx.send(tr)),
            Ok(None) => {
                can = true;
                break;
            }
            Err(e) => {
                err = Some(e);
                break;
            }
        }
    }
    drop(rx);
    let out = h
        .join()
        .map_err(|_| CoreError::Invalid("immunity shrink thread panicked".into()))?;
    if can || *cancel.borrow() {
        return Ok(None);
    }
    err.map_or(Ok(Some(out)), Err)
}
