use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use orbyn_contracts::{
    ImmunityComponentCapability, ImmunityEvaluationRequest, ImmunityRuleDecisionAction,
    ImmunityRuleDecisionRequest, ImmunityRuleState, ImmunityVerdict,
};
use tokio::sync::{Notify, watch};

use super::{
    ComponentCapability, ConfirmedFixEvent, ExecutionTrace, ImmunityRule, ImmunityTargetEvaluator,
    MAX_TRIGGER_TARGETS, OwnerSlot, RulePattern, ScheduleKind, Terminal, TransferSchedule,
    err_trace, evaluate_fix_trigger,
};
use crate::CoreConfig;
use crate::app::Core;
use crate::crew::counterexamples::test_support::{plain_core, trusted_project, untrusted_project};
use crate::error::CoreError;
use crate::testing::TempDir;

struct MockEvaluator {
    reproduce_failure: bool,
    wait_for_cancel: Option<Arc<Notify>>,
    first_seen: AtomicBool,
}

impl MockEvaluator {
    fn clean() -> Self {
        Self {
            reproduce_failure: false,
            wait_for_cancel: None,
            first_seen: AtomicBool::new(false),
        }
    }

    fn failing() -> Self {
        Self {
            reproduce_failure: true,
            wait_for_cancel: None,
            first_seen: AtomicBool::new(false),
        }
    }
}

#[async_trait]
impl ImmunityTargetEvaluator for MockEvaluator {
    async fn execute(
        &self,
        schedule: &TransferSchedule,
        mut cancel: watch::Receiver<bool>,
    ) -> crate::error::Result<ExecutionTrace> {
        if *cancel.borrow() {
            return Ok(err_trace());
        }
        if let Some(entered) = &self.wait_for_cancel {
            entered.notify_one();
            let _ = cancel.wait_for(|v| *v).await;
            return Ok(err_trace());
        }
        let fail = self.reproduce_failure && schedule.kind == ScheduleKind::StaleCompletionAttack;
        let _ = self.first_seen.swap(true, Ordering::SeqCst);
        let owner = if schedule.kind == ScheduleKind::NegativeControl || fail {
            OwnerSlot::Initial
        } else {
            OwnerSlot::Current
        };
        Ok(ExecutionTrace {
            terminal: Terminal::Completed,
            reported_violation: false,
            events: vec![(owner, Some(owner), fail)],
        })
    }
}

fn sample_rule(id: &str) -> ImmunityRule {
    ImmunityRule::extract(
        id,
        "Stale completion owner guard",
        "voice",
        "09b225ae81",
        RulePattern::OwnershipHandoff,
    )
    .unwrap()
}

fn wire_cap(id: &str) -> ImmunityComponentCapability {
    ImmunityComponentCapability {
        component_id: id.into(),
        owner_token_kind: "session_gen".into(),
        start_op: "start".into(),
        transfer_op: "transfer".into(),
        complete_op: "complete".into(),
        state_probe_op: "probe".into(),
    }
}

fn engine_cap(id: &str) -> ComponentCapability {
    ComponentCapability {
        component_id: id.into(),
        owner_token_kind: "session_gen".into(),
        start_op: "start".into(),
        transfer_op: "transfer".into(),
        complete_op: "complete".into(),
        state_probe_op: "probe".into(),
    }
}

#[tokio::test]
async fn rule_lifecycle_enforces_person_transitions_and_preview_trust_gates() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let (pid, _) = trusted_project(&core, &dir, "immunity-lifecycle");
    let (untrusted, _) = untrusted_project(&core, &dir, "immunity-untrusted");

    assert!(matches!(
        core.crew_immunity_propose_rule(&untrusted, sample_rule("r1")),
        Err(CoreError::FolderUntrusted)
    ));

    let proposed = core
        .crew_immunity_propose_rule(&pid, sample_rule("r1"))
        .unwrap();
    assert_eq!(proposed.state, ImmunityRuleState::Proposed);

    // Proposed -> Retired is forbidden directly; must go Proposed -> Active -> Retired.
    assert!(matches!(
        core.crew_immunity_decide_rule(
            &pid,
            "r1",
            ImmunityRuleDecisionRequest {
                action: ImmunityRuleDecisionAction::Retire,
                reason: None,
                digest: None,
            },
        ),
        Err(CoreError::Invalid(_))
    ));

    // Stale digest is refused.
    assert!(matches!(
        core.crew_immunity_decide_rule(
            &pid,
            "r1",
            ImmunityRuleDecisionRequest {
                action: ImmunityRuleDecisionAction::Accept,
                reason: None,
                digest: Some("stale".into()),
            },
        ),
        Err(CoreError::Stale(_))
    ));

    let active = core
        .crew_immunity_decide_rule(
            &pid,
            "r1",
            ImmunityRuleDecisionRequest {
                action: ImmunityRuleDecisionAction::Accept,
                reason: Some("Verified against historical fixtures".into()),
                digest: Some(proposed.digest.clone()),
            },
        )
        .unwrap();
    assert_eq!(active.state, ImmunityRuleState::Active);
    assert_eq!(
        active.decision_reason.as_deref(),
        Some("Verified against historical fixtures")
    );

    // Active -> Active or Active -> Reject is forbidden.
    for action in [
        ImmunityRuleDecisionAction::Accept,
        ImmunityRuleDecisionAction::Reject,
    ] {
        assert!(matches!(
            core.crew_immunity_decide_rule(
                &pid,
                "r1",
                ImmunityRuleDecisionRequest {
                    action,
                    reason: None,
                    digest: None,
                },
            ),
            Err(CoreError::Invalid(_))
        ));
    }

    let retired = core
        .crew_immunity_decide_rule(
            &pid,
            "r1",
            ImmunityRuleDecisionRequest {
                action: ImmunityRuleDecisionAction::Retire,
                reason: Some("Superseded by unified guard".into()),
                digest: None,
            },
        )
        .unwrap();
    assert_eq!(retired.state, ImmunityRuleState::Retired);

    // Proposed -> Rejected branch on a second rule.
    core.crew_immunity_propose_rule(&pid, sample_rule("r2"))
        .unwrap();
    let rejected = core
        .crew_immunity_decide_rule(
            &pid,
            "r2",
            ImmunityRuleDecisionRequest {
                action: ImmunityRuleDecisionAction::Reject,
                reason: Some("Not applicable to target".into()),
                digest: None,
            },
        )
        .unwrap();
    assert_eq!(rejected.state, ImmunityRuleState::Rejected);

    let view = core.crew_immunity_list(&pid).unwrap();
    assert_eq!(view.rules.len(), 2);

    // Preview off gate refuses list, decide, and evaluate.
    let mut off_cfg = CoreConfig::new(dir.path().join("data-off"), "http://127.0.0.1:1".into());
    off_cfg.crew_preview = false;
    let off_core = Core::open(off_cfg).unwrap();
    assert!(matches!(
        off_core.crew_immunity_list(&pid),
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn provisional_evaluations_never_auto_promote_or_mutate_permanent_rules() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let (pid, _) = trusted_project(&core, &dir, "immunity-sep");

    core.crew_immunity_propose_rule(&pid, sample_rule("rule-prop"))
        .unwrap();

    // Default production evaluator fails closed on a checkout missing the fixture and records zero runs.
    assert!(matches!(
        core.crew_immunity_evaluate(
            &pid,
            ImmunityEvaluationRequest {
                rule_id: "rule-prop".into(),
                target: wire_cap("billing"),
                target_revision: None,
                run_id: None,
                provisional: Some(true),
            },
        )
        .await,
        Err(CoreError::NotFound(_))
    ));
    assert!(core.crew_immunity_list(&pid).unwrap().runs.is_empty());

    // Missing evaluator fails closed and records zero runs.
    core.set_immunity_evaluator_for_test(None);
    assert!(matches!(
        core.crew_immunity_evaluate(
            &pid,
            ImmunityEvaluationRequest {
                rule_id: "rule-prop".into(),
                target: wire_cap("billing"),
                target_revision: None,
                run_id: None,
                provisional: Some(true),
            },
        )
        .await,
        Err(CoreError::Invalid(_))
    ));
    assert!(core.crew_immunity_list(&pid).unwrap().runs.is_empty());

    // Non-provisional evaluation on a Proposed rule is refused.
    core.set_immunity_evaluator_for_test(Some(Arc::new(MockEvaluator::failing())));
    assert!(matches!(
        core.crew_immunity_evaluate(
            &pid,
            ImmunityEvaluationRequest {
                rule_id: "rule-prop".into(),
                target: wire_cap("billing"),
                target_revision: None,
                run_id: None,
                provisional: Some(false),
            },
        )
        .await,
        Err(CoreError::Invalid(_))
    ));

    // Provisional evaluation runs and stays separate from permanent rule state/effectiveness.
    let prov_report = core
        .crew_immunity_evaluate(
            &pid,
            ImmunityEvaluationRequest {
                rule_id: "rule-prop".into(),
                target: wire_cap("billing"),
                target_revision: None,
                run_id: Some("prov-run-1".into()),
                provisional: Some(true),
            },
        )
        .await
        .unwrap();
    assert!(prov_report.provisional);
    assert_eq!(prov_report.verdict, ImmunityVerdict::FailureReproducedTwice);
    assert!(prov_report.attack_reproduced_twice);

    let view = core.crew_immunity_list(&pid).unwrap();
    assert_eq!(view.runs.len(), 1);
    assert!(view.runs[0].provisional);
    assert_eq!(view.rules[0].state, ImmunityRuleState::Proposed);
    assert_eq!(view.rules[0].effectiveness.true_positives, 0);

    // Person accepts rule -> Active, then non-provisional evaluation updates effectiveness.
    core.crew_immunity_decide_rule(
        &pid,
        "rule-prop",
        ImmunityRuleDecisionRequest {
            action: ImmunityRuleDecisionAction::Accept,
            reason: None,
            digest: None,
        },
    )
    .unwrap();
    core.set_immunity_evaluator_for_test(Some(Arc::new(MockEvaluator::clean())));
    let active_report = core
        .crew_immunity_evaluate(
            &pid,
            ImmunityEvaluationRequest {
                rule_id: "rule-prop".into(),
                target: wire_cap("permissions"),
                target_revision: None,
                run_id: None,
                provisional: Some(false),
            },
        )
        .await
        .unwrap();
    assert!(!active_report.provisional);
    assert_eq!(
        active_report.verdict,
        ImmunityVerdict::FixVerifiedWithControls
    );

    let view = core.crew_immunity_list(&pid).unwrap();
    assert_eq!(view.runs.len(), 2);
    assert_eq!(view.rules[0].state, ImmunityRuleState::Active);
    assert_eq!(view.rules[0].effectiveness.controls_passed, 2);

    // Live cancellation produces Cancelled verdict and does not update rule effectiveness.
    let entered = Arc::new(Notify::new());
    core.set_immunity_evaluator_for_test(Some(Arc::new(MockEvaluator {
        reproduce_failure: false,
        wait_for_cancel: Some(entered.clone()),
        first_seen: AtomicBool::new(false),
    })));
    let core_clone = core.clone();
    let pid_clone = pid.clone();
    let task = tokio::spawn(async move {
        core_clone
            .crew_immunity_evaluate(
                &pid_clone,
                ImmunityEvaluationRequest {
                    rule_id: "rule-prop".into(),
                    target: wire_cap("permissions"),
                    target_revision: None,
                    run_id: Some("cancel-run-1".into()),
                    provisional: Some(false),
                },
            )
            .await
    });
    entered.notified().await;
    assert!(core.cancel_immunity_run("cancel-run-1"));
    let cancelled_report = task.await.unwrap().unwrap();
    assert!(cancelled_report.cancelled);
    assert_eq!(cancelled_report.verdict, ImmunityVerdict::Cancelled);

    // Retired rule cannot be evaluated.
    core.crew_immunity_decide_rule(
        &pid,
        "rule-prop",
        ImmunityRuleDecisionRequest {
            action: ImmunityRuleDecisionAction::Retire,
            reason: None,
            digest: None,
        },
    )
    .unwrap();
    assert!(matches!(
        core.crew_immunity_evaluate(
            &pid,
            ImmunityEvaluationRequest {
                rule_id: "rule-prop".into(),
                target: wire_cap("permissions"),
                target_revision: None,
                run_id: None,
                provisional: Some(true),
            },
        )
        .await,
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn duplicate_in_flight_run_id_is_rejected_without_disturbing_live_cancel() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let (pid, _) = trusted_project(&core, &dir, "immunity-dup");
    core.crew_immunity_propose_rule(&pid, sample_rule("rule-dup"))
        .unwrap();

    let entered = Arc::new(Notify::new());
    core.set_immunity_evaluator_for_test(Some(Arc::new(MockEvaluator {
        reproduce_failure: false,
        wait_for_cancel: Some(entered.clone()),
        first_seen: AtomicBool::new(false),
    })));

    let core_clone = core.clone();
    let pid_clone = pid.clone();
    let live_task = tokio::spawn(async move {
        core_clone
            .crew_immunity_evaluate(
                &pid_clone,
                ImmunityEvaluationRequest {
                    rule_id: "rule-dup".into(),
                    target: wire_cap("permissions"),
                    target_revision: None,
                    run_id: Some("dup-run-1".into()),
                    provisional: Some(true),
                },
            )
            .await
    });
    entered.notified().await;

    // Duplicate in-flight run_id is rejected before touching or dropping the live cancel handle.
    assert!(matches!(
        core.crew_immunity_evaluate(
            &pid,
            ImmunityEvaluationRequest {
                rule_id: "rule-dup".into(),
                target: wire_cap("permissions"),
                target_revision: None,
                run_id: Some("dup-run-1".into()),
                provisional: Some(true),
            },
        )
        .await,
        Err(CoreError::Invalid(_))
    ));

    assert!(core.cancel_immunity_run("dup-run-1"));
    let cancelled_report = live_task.await.unwrap().unwrap();
    assert!(cancelled_report.cancelled);
    assert_eq!(cancelled_report.verdict, ImmunityVerdict::Cancelled);
}

#[tokio::test]
async fn concurrent_active_evaluations_accumulate_effectiveness_without_lost_updates() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let (pid, _) = trusted_project(&core, &dir, "immunity-conc");
    core.crew_immunity_propose_rule(&pid, sample_rule("rule-conc"))
        .unwrap();
    core.crew_immunity_decide_rule(
        &pid,
        "rule-conc",
        ImmunityRuleDecisionRequest {
            action: ImmunityRuleDecisionAction::Accept,
            reason: None,
            digest: None,
        },
    )
    .unwrap();
    core.set_immunity_evaluator_for_test(Some(Arc::new(MockEvaluator::clean())));

    let req1 = ImmunityEvaluationRequest {
        rule_id: "rule-conc".into(),
        target: wire_cap("billing"),
        target_revision: None,
        run_id: Some("conc-run-1".into()),
        provisional: Some(false),
    };
    let req2 = ImmunityEvaluationRequest {
        rule_id: "rule-conc".into(),
        target: wire_cap("permissions"),
        target_revision: None,
        run_id: Some("conc-run-2".into()),
        provisional: Some(false),
    };

    let (r1, r2) = tokio::join!(
        core.crew_immunity_evaluate(&pid, req1),
        core.crew_immunity_evaluate(&pid, req2),
    );
    assert_eq!(
        r1.unwrap().verdict,
        ImmunityVerdict::FixVerifiedWithControls
    );
    assert_eq!(
        r2.unwrap().verdict,
        ImmunityVerdict::FixVerifiedWithControls
    );

    let view = core.crew_immunity_list(&pid).unwrap();
    assert_eq!(view.runs.len(), 2);
    assert_eq!(view.rules[0].effectiveness.controls_passed, 4);
}

#[test]
fn autonomous_fix_trigger_produces_bounded_provisional_requests_only() {
    let mut targets = vec![engine_cap("billing"), engine_cap("billing")];
    for idx in 0..MAX_TRIGGER_TARGETS + 2 {
        targets.push(engine_cap(&format!("target-{idx}")));
    }
    let event = ConfirmedFixEvent {
        rule_id: "voice-handoff-1".into(),
        source_revision: "09b225ae81".into(),
        fix_commit: "d378272dd3".into(),
        source_component: "voice".into(),
        candidate_targets: targets,
    };

    let plan = evaluate_fix_trigger(&event).unwrap();
    assert_eq!(plan.requests.len(), MAX_TRIGGER_TARGETS);
    assert_eq!(plan.skipped_duplicates, 1);
    assert!(plan.truncated);
    assert!(
        plan.requests
            .iter()
            .all(|req| req.provisional == Some(true) && req.run_id.is_some())
    );
    assert_eq!(plan.requests[0].target.component_id, "billing");

    // Invalid candidate or revision fails closed.
    let mut bad = event.clone();
    bad.fix_commit = "../escape".into();
    assert!(matches!(
        evaluate_fix_trigger(&bad),
        Err(CoreError::Invalid(_))
    ));
}
