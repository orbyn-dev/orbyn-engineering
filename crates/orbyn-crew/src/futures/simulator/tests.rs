use super::{DivergenceClass::*, StepOutcome::*, StorageFaultMode::*, *};

fn sc(j: &str) -> SimScenario {
    serde_json::from_str(j).unwrap()
}

fn div(s: &SimScenario, m: StorageFaultMode) -> DivergencePoint {
    simulate_and_compare(s, m).first_divergent_write.unwrap()
}

fn pilot() -> SimScenario {
    let j = r#"{"name":"pilot","seed":6020,"operations":[{"op":"seedProfile","version":{"version":1,"minCompatibleVersion":1},"choice":"alpha"},{"op":"upgrade","toVersion":{"version":2,"minCompatibleVersion":2}},
        {"op":"saveChoice","choice":"beta","generation":2},{"op":"interruptWrite","pendingChoice":"gamma"},{"op":"reopen","asVersion":{"version":1,"minCompatibleVersion":1}},{"op":"reopen","asVersion":{"version":2,"minCompatibleVersion":2}}]}"#;
    sc(j)
}

#[test]
fn pilot_clean_and_fail_closed_downgrade() {
    let r = simulate_and_compare(&pilot(), Clean);
    assert_eq!(r.first_divergent_write, None);
    let t = &r.candidate_trace;
    assert_eq!(t.last().unwrap().durable_choice.as_deref(), Some("beta"));
    assert_eq!(t[3].outcome, RolledBackInterrupt);
    assert_eq!(t[4].outcome, RefusedDowngrade);
    assert_eq!(t[4].durable_choice.as_deref(), Some("beta"));
    assert_eq!(t[4].durable_version, Some(ProfileVersion::v2()));
}

#[test]
fn seeded_lost_update_and_unsafe_downgrade_are_deterministic() {
    let s = pilot();
    let d = div(&s, LostUpdateOnInterrupt);
    assert_eq!(d, div(&s, LostUpdateOnInterrupt));
    assert_eq!((d.step_index, d.class), (3, LostUpdate));
    assert_eq!([&d.expected_durable, &d.actual_durable], ["beta", "alpha"]);

    let u = div(&s, UnsafeDowngradeOverwrite);
    assert_eq!((u.step_index, u.class), (4, UnsafeDowngrade));
    assert_eq!([&u.expected_durable, &u.actual_durable], ["beta", "alpha"]);
}

#[test]
fn delayed_read_offline_reconnect_and_bounded_history() {
    let j = r#"{"name":"delayed","seed":7,"operations":[
        {"op":"seedProfile","version":{"version":1,"minCompatibleVersion":1},"choice":"init"},{"op":"advanceClock","deltaMs":50},
        {"op":"saveChoice","choice":"fresh","generation":2},{"op":"delayedRead","readAtMs":10,"staleChoice":"init"},
        {"op":"offlineEdit","choice":"offline"},{"op":"accumulateHistory","entries":9999},{"op":"reconnect"}]}"#;
    let s = sc(j);
    let c = simulate_and_compare(&s, Clean);
    assert_eq!(c.first_divergent_write, None);
    let t = &c.control_trace;
    assert_eq!(t.last().unwrap().durable_choice.as_deref(), Some("offline"));
    assert_eq!(t[3].outcome, IgnoredStaleRead);
    assert_eq!(t[4].outcome, QueuedOffline);
    assert_eq!(t[5].history_entries, 256);

    let d = div(&s, StaleReadUndoRollback);
    assert_eq!((d.step_index, d.class), (3, StaleReadRollback));
    assert_eq!([&d.expected_durable, &d.actual_durable], ["fresh", "init"]);
}

#[test]
fn generator_and_minimization_are_deterministic() {
    let g1 = SyntheticHistoryGenerator::new(42, 20).generate();
    let g2 = SyntheticHistoryGenerator::new(42, 20).generate();
    assert_eq!((&g1, g1.operations.len()), (&g2, 20));
    let m1 = minimize_divergence(&pilot(), LostUpdateOnInterrupt).unwrap();
    let m2 = minimize_divergence(&pilot(), LostUpdateOnInterrupt).unwrap();
    assert_eq!((&m1, m1.operations.len()), (&m2, 2));
    assert_eq!(div(&m1, LostUpdateOnInterrupt).class, LostUpdate);

    let er = simulate_and_compare(&sc(r#"{"name":"e","seed":0,"operations":[]}"#), Clean);
    assert_eq!(er.first_divergent_write, None);
    let mj = r#"{"name":"m","seed":1,"operations":[{"op":"seedProfile","version":{"version":1,"minCompatibleVersion":1},"choice":"a"},
        {"op":"saveChoice","choice":"b","generation":18446744073709551615},{"op":"concurrentWrite","choiceA":"x","choiceB":"y"}]}"#;
    let mr = simulate_and_compare(&sc(mj), Clean);
    assert_eq!(mr.candidate_trace[2].durable_choice.as_deref(), Some("y"));
}
