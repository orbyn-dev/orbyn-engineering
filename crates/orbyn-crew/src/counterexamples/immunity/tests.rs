use {super::*, OwnerSlot::*, StepOp::*, TransferVerdict::*};

fn cap(id: &str, p: &str) -> ComponentCapability {
    ComponentCapability {
        component_id: id.into(),
        owner_token_kind: format!("{p}_tok"),
        start_op: format!("{p}_start"),
        transfer_op: format!("{p}_xfer"),
        complete_op: format!("{p}_done"),
        state_probe_op: format!("{p}_probe"),
    }
}

fn mock(sched: &TransferSchedule, stale: bool, max_h: u64, noisy: bool) -> ExecutionTrace {
    let (mut act, mut on, mut bad, mut events) = (Initial, [false; 2], false, Vec::new());
    for s in &sched.steps {
        let (k, mut app) = (usize::from(s.owner == Current), None);
        match s.kind {
            StartWork => on[k] = true,
            TransferOwnership => (act, on[k]) = (s.owner, false),
            DeliverCompletion => {
                if on[k] && (stale || (s.owner == act && s.hold_ms < max_h)) {
                    app = Some(s.owner);
                    if s.owner != act {
                        (bad, act) = (true, s.owner);
                    }
                }
            }
            Probe => {}
        }
        events.push((act, app, bad));
    }
    ExecutionTrace {
        terminal: Terminal::Completed,
        reported_violation: noisy,
        events,
    }
}

#[test]
fn immunity_transfer_controls_shrink_and_lifecycle() {
    let p = RulePattern::OwnershipHandoff;
    let mut r = ImmunityRule::extract("v1", "Stale guard", "voice", "09b225ae81", p).unwrap();
    let (b, pm) = (cap("useOrgBilling", "b"), cap("permissionsBridge", "p"));
    let ev = |x: &TransferSchedule, st, mh, ny| evaluate_transfer(x, &mock(x, st, mh, ny));
    for (t, op0) in [(&b, "b_start"), (&pm, "p_start")] {
        let s = transfer_and_plan(&r, t).unwrap();
        assert!(s.len() == 4 && s[0].steps[0].op == op0);
        let v1 = ev(&s[0], true, u64::MAX, false);
        assert!(matches!(v1, Fail(_)) && v1 == ev(&s[0], true, u64::MAX, false));
        let o = shrink_failure(&s[0], |x| mock(x, true, u64::MAX, false));
        let ks: Vec<_> = o.schedule.steps.iter().map(|x| x.kind).collect();
        assert!(o.verified && ks == [StartWork, TransferOwnership, DeliverCompletion]);
        assert!(s.iter().all(|x| ev(x, false, 9_999, false) == Pass));
    }
    assert!(
        r.retire().is_err() && r.accept().is_ok() && r.accept().is_err() && r.reject().is_err()
    );
    let s = transfer_and_plan(&r, &b).unwrap();
    s.iter()
        .for_each(|x| r.effectiveness.record(x.kind, &ev(x, false, 500, false)));
    let e = &r.effectiveness;
    assert!(e.controls_failed > 0 && e.needs_review() && e.recommend_retire());
    let n = ev(&s[0], false, 9_999, true);
    r.effectiveness.record(s[0].kind, &n);
    assert!(n == FalsePositive && r.effectiveness.false_positive_rate_permille() == 1_000);
    r.retire().unwrap();
    assert!(transfer_and_plan(&r, &b).is_err());
    let mut j = ImmunityRule::extract("v2", "T", "src", "1", p).unwrap();
    assert!(j.reject().is_ok() && j.retire().is_err());
    let bad = |id, t| ImmunityRule::extract(id, t, "c", "1", p).is_err();
    let tok = format!("{}{}", "ghp_", "123456789012345678901234567890123456");
    assert!(bad("r1", "") && bad("r1", "ok\n") && bad("r1", "run /bin/sh") && bad("r1", &tok));
    assert!(["..", ".a", "a.", "a..b"].iter().all(|id| bad(id, "T")));
    let mut sat = EffectivenessLedger::default();
    (sat.true_positives, sat.false_positives) = (u32::MAX, u32::MAX);
    sat.record(s[0].kind, &n);
    assert!(sat.false_positives == u32::MAX && sat.false_positive_rate_permille() == 500);
}
