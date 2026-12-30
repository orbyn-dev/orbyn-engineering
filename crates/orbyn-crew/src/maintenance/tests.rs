use super::{
    BlockReason::*, DeferReason::*, DispatchDecision::*, EscalationReason::*, MaintenanceMode::*,
    MaintenanceWorkflow::*, RequestedAction::*, RestartDisposition::*, TriggerOrigin::*, *,
};
#[derive(Clone)]
struct Fx(MaintenancePolicy, JobIdentityInput, RuntimeContext);
#[track_caller]
fn chk(f: &Fx, o: TriggerOrigin, a: RequestedAction, w: DispatchDecision) {
    assert_eq!(evaluate_dispatch(&f.0, &o, &a, &f.1, &f.2), w);
}
#[test]
fn policy_validation_and_dispatch_engine() {
    let wfs = [
        Counterexamples,
        BugImmunity,
        FutureStateSimulator,
        IntentDebugger,
        ComplexityReduction,
        TimeMachine,
    ];
    let p = MaintenancePolicy {
        project_trusted: true,
        mode: Autonomous,
        enabled_workflows: wfs.into_iter().collect(),
        allowed_paths: ["b".into(), "a".into()].into(),
        approved_runner_digest: Some("sha256:v1".into()),
        max_concurrency: 2,
        time_budget_secs: 300,
        cost_budget_cents: 500,
        continuous_interval_secs: Some(900),
        ..Default::default()
    };
    assert!(p.validate().is_ok());
    let mut p2 = p.clone();
    p2.allowed_paths = ["a".into(), "b".into(), "a".into()].into();
    assert_eq!(p.policy_version(), p2.policy_version());
    let j = serde_json::to_string(&p).unwrap();
    assert!(j.contains("projectTrusted") && serde_json::from_str::<MaintenancePolicy>(&j).is_ok());
    let bad = |op: &dyn Fn(&mut MaintenancePolicy)| {
        let mut c = p.clone();
        op(&mut c);
        assert!(c.validate().is_err());
    };
    bad(&|x| x.quiet_hours_utc = Some((24, 6)));
    bad(&|x| x.quiet_hours_utc = Some((5, 5)));
    bad(&|x| x.time_budget_secs = 0);
    bad(&|x| x.continuous_interval_secs = Some(0));
    bad(&|x| (x.mode, x.continuous_interval_secs) = (Continuous, None));
    bad(&|x| x.allowed_roles = (0..65).map(|n| format!("r{n}")).collect());
    for s in "../x|a/ .. /b|/etc/passwd|C:\\win|\\\\srv\\s|a\nb".split('|') {
        bad(&|x| _ = x.allowed_paths.insert(s.into()));
    }
    bad(&|x| _ = x.allowed_tools.insert("x".repeat(257)));
    bad(&|x| _ = x.allowed_tools.insert("AKIAIOSFODNN7EXAMPLE".into()));
    let i = JobIdentityInput {
        project_id: "p1".into(),
        source_revision: "r1".into(),
        trigger_evidence_digest: "ev".into(),
        policy_version: p.policy_version(),
        ..Default::default()
    };
    let c = RuntimeContext {
        current_revision: "r1".into(),
        runner_available: true,
        ..Default::default()
    };
    let mut f = Fx(p, i, c);
    let b = |reason| Block { reason };
    let d = |reason| Defer { reason };
    let e = |reason| EscalateToHuman { reason };
    let adm = |x: &Fx, provisional_only| Admit {
        job_key: compute_job_key(&x.1),
        provisional_only,
    };
    let dup = |existing_job_key| CoalesceDuplicate { existing_job_key };
    for wf in wfs {
        f.1.workflow = wf;
        let k = compute_job_key(&f.1);
        chk(&f, UserCorrection, ObserveCheck, adm(&f, false));
        f.2.existing_job_keys.insert(k.clone());
        chk(&f, UserCorrection, ObserveCheck, dup(k));
    }
    f.2.existing_job_keys.clear();
    let mut t = f.clone();
    t.0.mode = Observe;
    t.1.policy_version = t.0.policy_version();
    let rep = IsolatedRepair {
        feature_key: "f1".into(),
    };
    let mm = b(ModeForbidsMutation);
    chk(&t, ConfirmedFix, rep.clone(), mm.clone());
    let pv = |c, s, d| ProvisionalCounterexample {
        is_calibration: c,
        schema_valid: s,
        digest_verified: d,
    };
    let rr = ReproducibleRegression;
    let cal = b(CalibrationRejected);
    let inv = b(InvalidProvisionalInput);
    chk(&t, rr.clone(), pv(true, true, true), cal);
    chk(&t, rr.clone(), pv(false, false, true), inv.clone());
    chk(&t, rr, pv(false, true, true), adm(&t, true));
    chk(&f, ScheduledRevalidation, ObserveCheck, mm);
    t.0.mode = Continuous;
    t.1.policy_version = t.0.policy_version();
    chk(&t, ScheduledRevalidation, ObserveCheck, inv.clone());
    t.1.schedule_bucket = Some("2026-12-29T14".into());
    chk(&t, ScheduledRevalidation, ObserveCheck, adm(&t, false));
    let ver = |a: &str, b: &str| IndependentVerify {
        repair_bot_id: a.into(),
        verifier_bot_id: b.into(),
    };
    let ro = RepairOutcome {
        parent_job_id: "j1".into(),
    };
    let vo = VerifierOutcome {
        parent_job_id: "j1".into(),
    };
    let ppc = e(PermanentPolicyChangeRequiresHuman);
    chk(&f, StorageChange, PermanentPolicyChange, ppc);
    chk(&f, ro.clone(), rep.clone(), b(RecursiveRepairBlocked));
    chk(&f, vo.clone(), rep.clone(), b(RecursiveRepairBlocked));
    chk(&f, vo, ver(" b1 ", "b1"), b(SelfVerificationForbidden));
    let m = |op: fn(&mut Fx), w| {
        let mut x = f.clone();
        op(&mut x);
        chk(&x, FeatureCompleted, ObserveCheck, w);
    };
    m(|x| x.0.mode = Off, b(PolicyOff));
    m(|x| x.2.quota_held = true, d(QuotaHold));
    m(|x| x.2.active_jobs = 2, d(ConcurrencyFull));
    m(|x| x.2.spent_cost_cents = 500, b(BudgetExhausted));
    m(|x| x.2.runner_available = false, b(MissingRunner));
    m(|x| x.2.current_revision = "r2".into(), b(StaleRevision));
    m(|x| x.1.policy_version = "old".into(), b(StaleRevision));
    m(|x| x.2.current_hour_utc = 24, inv);
    m(|x| x.0.paused = true, b(PausedOrRevoked));
    m(|x| x.0.revoked = true, b(PausedOrRevoked));
    m(|x| x.0.project_trusted = false, b(ProjectUntrusted));
    m(|x| x.0.enabled_workflows.clear(), b(WorkflowDisabled));
    f.2.repair_attempts_for_feature_rev = 2;
    chk(&f, ro, ver("b1", "b2"), adm(&f, false));
    let ex = e(RepairAttemptsExhausted);
    chk(&f, DependencyChange, rep.clone(), ex);
    let k2 = compute_job_key(&f.1);
    f.2.existing_job_keys.insert(k2.clone());
    chk(&f, DependencyChange, rep, dup(k2));
    (f.0.quiet_hours_utc, f.2.current_hour_utc) = (Some((22, 6)), 23);
    f.1.policy_version = f.0.policy_version();
    chk(&f, FeatureCompleted, ObserveCheck, d(QuietHours));
    let eq = |a, b, c, w| assert_eq!(reconcile_after_restart(a, b, c), w);
    eq(true, true, false, PauseForHumanUncertainEffect);
    eq(true, false, true, AlreadySettled);
    eq(true, false, false, SafeResume);
    eq(false, false, true, AlreadySettled);
}
