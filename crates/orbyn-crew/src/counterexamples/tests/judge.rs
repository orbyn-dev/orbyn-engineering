use super::*;

// ---------------------------------------------------------------------------
// judge.rs
// ---------------------------------------------------------------------------

#[test]
fn transient_detail_mismatch_is_caught_even_when_the_final_content_is_correct() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    let samples = vec![
        initial(),
        ready(1, 60, OLD),
        Sample::new(2, 80, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(OLD),
        completed(3, 120, NEW),
    ];
    let observation = Observation::completed(samples);
    // The last (final-state) frame is consistent and completes.
    let last = observation.samples.last().unwrap();
    assert_eq!(last.detail.as_deref(), Some(NEW));
    assert_eq!(last.body.as_deref(), Some(NEW));

    for rule in [Rule::identity(), Rule::Completion] {
        let mut rule_spec = spec.clone();
        rule_spec.rule = rule;
        let result = judge(&rule_spec, &schedule, &observation);
        assert_eq!(result.verdict, Verdict::Fail, "rule {rule:?}");
        assert_eq!(result.violation, Some(ViolationKind::DetailMismatch));
        assert_eq!(result.earliest.as_ref().unwrap().seq, 2);
        assert_eq!(
            result.earliest.as_ref().unwrap().selected.as_deref(),
            Some(NEW)
        );
        assert_eq!(
            result.earliest.as_ref().unwrap().detail.as_deref(),
            Some(OLD)
        );
        assert_eq!(result.samples, 4);
        assert!(
            result.completed,
            "completion was observed before the transient frame"
        );
        assert!(
            result
                .reason
                .as_deref()
                .unwrap()
                .contains("outside a loading transition")
        );
    }
}

#[test]
fn completion_rule_uses_the_same_frame_checks_and_only_relaxes_selection_minimum() {
    let spec = completion_switch_spec();
    let schedule = schedule(vec![
        ScenarioStep::open(),
        ScenarioStep::select(OLD),
        ScenarioStep::wait_for(OLD),
        ScenarioStep::select(NEW),
    ]);
    // A non-loading selected/detail disagreement fails under completion too.
    let stale = Observation::completed(vec![
        ready(1, 60, OLD),
        Sample::new(2, 80, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(OLD),
        completed(3, 120, NEW),
    ]);
    let result = judge(&spec, &schedule, &stale);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::DetailMismatch));

    // A body mismatch fails under completion too.
    let body = Observation::completed(vec![
        Sample::new(1, 60, "loading")
            .selected(NEW)
            .detail(OLD)
            .body(NEW)
            .loading(),
        completed(2, 120, NEW),
    ]);
    let result = judge(&spec, &schedule, &body);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::BodyMismatch));

    // A valid loading transition and completion pass.
    let clean = Observation::completed(vec![
        labeled_loading(1, 40, NEW, OLD),
        blank_loading(2, 80, NEW),
        completed(3, 120, NEW),
    ]);
    assert_eq!(judge(&spec, &schedule, &clean).verdict, Verdict::Pass);
}

#[test]
fn legitimate_loading_states_are_allowed() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    let blank = Observation::completed(vec![
        initial(),
        blank_loading(1, 40, NEW),
        completed(2, 120, NEW),
    ]);
    let result = judge(&spec, &schedule, &blank);
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.violation, None);
    assert!(result.completed);

    // Previous item clearly labeled, its actions disabled, while another row is selected.
    let labeled = Observation::completed(vec![
        initial(),
        labeled_loading(1, 40, NEW, OLD),
        completed(2, 120, NEW),
    ]);
    let result = judge(&spec, &schedule, &labeled);
    assert_eq!(result.verdict, Verdict::Pass);

    // Previous label with no body yet is also a legitimate loading transition.
    let labeled_body_none = Observation::completed(vec![
        Sample::new(1, 40, "loading")
            .selected(NEW)
            .detail(OLD)
            .loading(),
        completed(2, 120, NEW),
    ]);
    assert_eq!(
        judge(&spec, &schedule, &labeled_body_none).verdict,
        Verdict::Pass
    );
}

#[test]
fn loading_states_with_mismatched_content_or_enabled_wrong_actions_fail() {
    let spec = simple_spec();
    let schedule = switch_schedule();

    // Previous label with enabled actions while another row is selected.
    let wrong_action = Observation::completed(vec![
        Sample::new(1, 40, "loading")
            .selected(NEW)
            .detail(OLD)
            .body(OLD)
            .actions(&[OLD])
            .loading(),
        completed(2, 120, NEW),
    ]);
    let result = judge(&spec, &schedule, &wrong_action);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::ActionMismatch));
    assert_eq!(result.earliest.as_ref().unwrap().seq, 1);
    assert!(result.earliest.as_ref().unwrap().loading);

    // Body belongs to another item than the heading, even while loading.
    let wrong_body = Observation::completed(vec![
        Sample::new(1, 40, "loading")
            .selected(NEW)
            .detail(OLD)
            .body(NEW)
            .loading(),
        completed(2, 120, NEW),
    ]);
    let result = judge(&spec, &schedule, &wrong_body);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::BodyMismatch));

    // A body with no detail heading.
    let body_no_heading = Observation::completed(vec![
        Sample::new(1, 40, "loading")
            .selected(NEW)
            .body(OLD)
            .loading(),
        completed(2, 120, NEW),
    ]);
    assert_eq!(
        judge(&spec, &schedule, &body_no_heading).violation,
        Some(ViolationKind::BodyMismatch)
    );

    // Enabled actions with no heading.
    let actions_no_heading = Observation::completed(vec![
        Sample::new(1, 40, "ready").selected(NEW).actions(&[NEW]),
        completed(2, 120, NEW),
    ]);
    assert_eq!(
        judge(&spec, &schedule, &actions_no_heading).violation,
        Some(ViolationKind::ActionMismatch)
    );

    // An enabled action for another item.
    let action_other = Observation::completed(vec![
        ready(1, 40, OLD).actions(&[OLD, NEW]),
        completed(2, 120, NEW),
    ]);
    assert_eq!(
        judge(&spec, &schedule, &action_other).violation,
        Some(ViolationKind::ActionMismatch)
    );

    // Detail mismatch outside a loading transition.
    let stale = Observation::completed(vec![
        Sample::new(1, 40, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(OLD),
        completed(2, 120, NEW),
    ]);
    assert_eq!(
        judge(&spec, &schedule, &stale).violation,
        Some(ViolationKind::DetailMismatch)
    );
}

#[test]
fn earliest_sample_and_within_sample_priority_are_deterministic() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    // Samples supplied out of order; seq decides the earliest observation.
    let samples = vec![
        // seq 3: detail mismatch
        Sample::new(3, 300, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(OLD),
        // seq 1: body mismatch wins over an action mismatch in the same frame
        Sample::new(1, 100, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(NEW)
            .actions(&[NEW]),
        completed(4, 400, NEW),
    ];
    let result = judge(&spec, &schedule, &Observation::completed(samples));
    assert_eq!(result.violation, Some(ViolationKind::BodyMismatch));
    assert_eq!(result.earliest.as_ref().unwrap().seq, 1);

    // Body matches (body absent), action mismatch beats a detail mismatch.
    let samples = vec![
        Sample::new(2, 200, "ready")
            .selected(NEW)
            .detail(OLD)
            .actions(&[NEW]),
        completed(3, 300, NEW),
    ];
    let result = judge(&spec, &schedule, &Observation::completed(samples));
    assert_eq!(result.violation, Some(ViolationKind::ActionMismatch));
    assert_eq!(result.earliest.as_ref().unwrap().seq, 2);

    // Body matches; no actions enabled; detail mismatch is the remaining failure.
    let samples = vec![
        Sample::new(2, 200, "ready").selected(NEW).detail(OLD),
        completed(3, 300, NEW),
    ];
    let result = judge(&spec, &schedule, &Observation::completed(samples));
    assert_eq!(result.violation, Some(ViolationKind::DetailMismatch));
}

#[test]
fn an_empty_page_can_never_pass_even_with_a_completed_flag() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    for rule in [Rule::identity(), Rule::Completion] {
        let mut rule_spec = spec.clone();
        rule_spec.rule = rule;
        // An empty page that ends normally.
        let empty = Observation::completed(vec![
            initial(),
            Sample::new(1, 40, "loading").selected(NEW).loading(),
        ]);
        let result = judge(&rule_spec, &schedule, &empty);
        assert_eq!(result.verdict, Verdict::Inconclusive);
        assert_eq!(result.violation, Some(ViolationKind::NotCompleted));
        assert!(!result.completed);
        assert!(result.earliest.is_none());

        // A completed flag on a page with no visible detail/body does not pass.
        let lying =
            Observation::completed(vec![Sample::new(1, 40, "ready").selected(NEW).completed()]);
        let result = judge(&rule_spec, &schedule, &lying);
        assert_eq!(result.verdict, Verdict::Inconclusive);
        assert_eq!(result.violation, Some(ViolationKind::NotCompleted));
        assert!(!result.completed);

        // Completed content for the wrong item does not complete the target.
        let wrong_item = Observation::completed(vec![ready(1, 40, OLD).completed()]);
        let result = judge(&rule_spec, &schedule, &wrong_item);
        assert_eq!(result.verdict, Verdict::Inconclusive);
        assert_eq!(result.violation, Some(ViolationKind::NotCompleted));
        assert!(!result.completed);
        assert!(result.reason.as_deref().unwrap().contains(NEW));
    }
}

#[test]
fn timeout_observer_and_fixture_errors_are_inconclusive_and_never_a_pass() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    // Even with a violating frame, an incomplete run is inconclusive, not a finding.
    let violating = vec![
        Sample::new(1, 60, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(OLD),
        completed(2, 120, NEW),
    ];
    let timed_out = judge(&spec, &schedule, &Observation::timed_out(violating.clone()));
    assert_eq!(timed_out.verdict, Verdict::Inconclusive);
    assert_eq!(timed_out.violation, Some(ViolationKind::TimedOut));
    assert_eq!(timed_out.earliest, None);

    let missing = judge(
        &spec,
        &schedule,
        &Observation::with_terminal(Terminal::ObserverMissing, violating.clone()),
    );
    assert_eq!(missing.verdict, Verdict::Inconclusive);
    assert_eq!(missing.violation, Some(ViolationKind::ObserverMissing));

    let broken = judge(
        &spec,
        &schedule,
        &Observation::with_terminal(Terminal::FixtureError, violating),
    );
    assert_eq!(broken.verdict, Verdict::Inconclusive);
    assert_eq!(broken.violation, Some(ViolationKind::FixtureError));

    let no_samples = judge(&spec, &schedule, &Observation::completed(Vec::new()));
    assert_eq!(no_samples.verdict, Verdict::Inconclusive);
    assert_eq!(no_samples.violation, Some(ViolationKind::ObserverMissing));
    assert_eq!(no_samples.samples, 0);
    assert!(no_samples.reason.as_deref().unwrap().contains("no samples"));
}

#[test]
fn identity_check_flags_can_be_disabled() {
    let schedule = switch_schedule();
    // A non-loading selected/detail disagreement that body and action checks ignore.
    let observation = Observation::completed(vec![
        Sample::new(1, 60, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(OLD),
        Sample::new(2, 120, "ready")
            .selected(NEW)
            .detail(NEW)
            .body(NEW)
            .actions(&[NEW])
            .completed(),
    ]);
    let full = ScenarioSpec::new(
        "full identity",
        FixtureKind::ReviewsSwitchIdentity,
        items(),
        Rule::identity(),
        simple_spec().steps,
        CacheMode::Cold,
    );
    assert_eq!(judge(&full, &schedule, &observation).verdict, Verdict::Fail);

    let detail_off = ScenarioSpec::new(
        "detail check off",
        FixtureKind::ReviewsSwitchIdentity,
        items(),
        Rule::Identity {
            detail: false,
            body: true,
            actions: true,
        },
        simple_spec().steps,
        CacheMode::Cold,
    );
    assert_eq!(
        judge(&detail_off, &schedule, &observation).verdict,
        Verdict::Pass
    );

    // With detail and body checks disabled, a mismatched body is ignored while
    // the enabled actions check still catches stale actions.
    let body_off = ScenarioSpec::new(
        "body check off",
        FixtureKind::ReviewsSwitchIdentity,
        items(),
        Rule::Identity {
            detail: false,
            body: false,
            actions: true,
        },
        simple_spec().steps,
        CacheMode::Cold,
    );
    let body_mismatch = Observation::completed(vec![
        Sample::new(1, 60, "ready")
            .selected(NEW)
            .detail(NEW)
            .body(OLD)
            .actions(&[OLD]),
        completed(2, 120, NEW),
    ]);
    // With actions enabled for the previous item under the new selection the
    // action check still catches it.
    assert_eq!(
        judge(&body_off, &schedule, &body_mismatch).verdict,
        Verdict::Fail
    );
    let body_only = Observation::completed(vec![
        Sample::new(1, 60, "ready")
            .selected(NEW)
            .detail(NEW)
            .body(OLD),
        completed(2, 120, NEW),
    ]);
    assert_eq!(
        judge(&body_off, &schedule, &body_only).verdict,
        Verdict::Pass
    );
}

#[test]
fn reduced_schedules_are_judged_and_mismatched_schedules_are_inconclusive() {
    let spec = simple_spec();
    // A reduced identity schedule with a single selection is structurally valid
    // and can be judged (reduction may legitimately reach it).
    let reduced = schedule(vec![ScenarioStep::open(), ScenarioStep::select(NEW)]);
    let result = judge(&spec, &reduced, &clean_observation(NEW));
    assert_eq!(result.verdict, Verdict::Pass);

    let unknown = schedule(vec![ScenarioStep::open(), ScenarioStep::select("ghost")]);
    let result = judge(&spec, &unknown, &clean_observation(NEW));
    assert_eq!(result.verdict, Verdict::Inconclusive);
    assert_eq!(result.violation, Some(ViolationKind::FixtureError));

    let no_select = schedule(vec![ScenarioStep::open(), ScenarioStep::wait_for(OLD)]);
    let result = judge(&spec, &no_select, &clean_observation(NEW));
    assert_eq!(result.verdict, Verdict::Inconclusive);
    assert_eq!(result.violation, Some(ViolationKind::FixtureError));
}

#[test]
fn sample_and_result_json_mirror_the_contract_shapes() {
    let sample = Sample::new(7, 420, "loading")
        .selected(NEW)
        .detail(OLD)
        .actions(&[OLD])
        .loading();
    let value = serde_json::to_value(&sample).unwrap();
    assert_eq!(value["seq"], 7);
    assert_eq!(value["tMs"], 420);
    assert_eq!(value["phase"], "loading");
    assert_eq!(value["selected"], NEW);
    assert_eq!(value["detail"], OLD);
    assert_eq!(value["actions"], serde_json::json!([OLD]));
    assert_eq!(value["loading"], true);
    assert_eq!(value["completed"], false);
    assert!(
        value.get("body").is_none(),
        "absent optional fields are omitted"
    );

    let parsed: Sample = serde_json::from_str(
        r#"{"seq":1,"tMs":40,"phase":"ready","selected":"new","actions":[],"loading":false,"completed":true}"#,
    )
    .unwrap();
    assert_eq!(parsed.detail, None);
    assert_eq!(parsed.body, None);
    assert!(parsed.completed);
    assert!(serde_json::from_str::<Sample>(
        r#"{"seq":1,"tMs":40,"phase":"ready","actions":[],"loading":false,"completed":false,"extra":1}"#
    )
    .is_err());

    let result = ScheduleResult {
        verdict: Verdict::Fail,
        violation: Some(ViolationKind::ActionMismatch),
        earliest: Some(ready(1, 40, OLD)),
        samples: 3,
        completed: false,
        reason: Some("test".into()),
    };
    let value = serde_json::to_value(&result).unwrap();
    assert_eq!(value["verdict"], "fail");
    assert_eq!(value["violation"], "actionMismatch");
    assert_eq!(value["samples"], 3);
    assert_eq!(value["completed"], false);
    assert!(value["earliest"].is_object());
}
