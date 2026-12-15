use super::*;

#[test]
fn separate_override_survives_restart_even_when_colors_match() {
    let mut fixture = Fixture::theme();
    fixture.storage = Storage::ResolvedAndOverride;
    fixture.behavior = Behavior::UseOverride;
    let report = run(&fixture);
    assert_eq!(report.outcome, Outcome::Preserved);
    let pair = report.pair.unwrap();
    assert_eq!(pair.first.before, pair.second.before);
    assert_ne!(pair.first.persisted, pair.second.persisted);
    assert_ne!(pair.first.actual, pair.second.actual);
}

#[test]
fn resolved_only_erases_the_difference_and_reports_the_shortest_witness() {
    let fixture = Fixture::theme();
    let report = run(&fixture);
    assert_eq!(report.outcome, Outcome::Decision);
    assert_eq!(report.histories_examined, 13);
    assert!(report.legacy_ambiguous);
    let pair = report.pair.unwrap();
    assert_eq!(pair.first.actions, vec![]);
    assert_eq!(pair.second.actions, vec![Action::ChooseInitial]);
    assert_eq!(pair.first.persisted, pair.second.persisted);
    assert_eq!(pair.first.actual, Value::Dark);
    assert_eq!(pair.second.actual, Value::Dark);
    assert_eq!(pair.first.explicit_wins, Value::Light);
    assert_eq!(pair.second.explicit_wins, Value::Dark);
    assert_eq!(pair.first.current_default_wins, Value::Light);
    assert_eq!(pair.second.current_default_wins, Value::Light);
}

#[test]
fn settled_policy_does_not_raise_a_new_question() {
    let mut fixture = Fixture::permissions();
    fixture.settled_policy = Some(Rule::CurrentDefaultWins);
    fixture.behavior = Behavior::FollowDefault;
    assert_eq!(run(&fixture).outcome, Outcome::Settled);
    fixture.settled_policy = Some(Rule::ExplicitWins);
    let report = run(&fixture);
    assert_eq!(report.outcome, Outcome::Regression);
    let pair = report.pair.unwrap();
    assert_ne!(pair.second.actual, pair.second.explicit_wins);
    fixture.storage = Storage::ResolvedAndSource;
    fixture.behavior = Behavior::UseOverride;
    assert_eq!(run(&fixture).outcome, Outcome::Settled);
}

#[test]
fn limits_and_missing_evidence_never_become_a_dismissal() {
    let mut fixture = Fixture::notifications();
    fixture.actions.push(Action::Save);
    let report = run(&fixture);
    assert_eq!(report.outcome, Outcome::Inconclusive);
    assert!(report.histories_examined <= 16);
    assert!(report.pair.is_none());
    fixture.actions.pop();
    fixture.storage = Storage::Incomplete;
    assert_eq!(run(&fixture).outcome, Outcome::Inconclusive);
    fixture.storage = Storage::ResolvedOnly;
    fixture.future_default = Value::Dark;
    assert_eq!(run(&fixture).outcome, Outcome::Inconclusive);
    assert_eq!(
        search(&Fixture::theme(), || true).outcome,
        Outcome::Inconclusive
    );
}

#[test]
fn stable_replay_has_no_cross_run_state() {
    let fixture = Fixture::notifications();
    let wire = serde_json::to_value(&fixture).unwrap();
    assert_eq!(wire["domain"], "notifications");
    assert_eq!(wire["storage"], "resolvedOnly");
    let decoded: Fixture = serde_json::from_value(wire).unwrap();
    let report = run(&decoded);
    assert_eq!(report, run(&fixture));
    let encoded = serde_json::to_value(&report).unwrap();
    assert_eq!(encoded["outcome"], "decision");
    assert_eq!(report, serde_json::from_value::<Report>(encoded).unwrap());
}
