use super::*;

fn p6_items() -> Vec<ScenarioItem> {
    items()
}

fn inbox_spec() -> ScenarioSpec {
    ScenarioSpec::new(
        "An unsent draft stays after visiting the Inbox",
        FixtureKind::InboxDraftPreservation,
        p6_items(),
        Rule::Preservation,
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(NEW),
            ScenarioStep::wait_for(NEW),
        ],
        CacheMode::Cold,
    )
}

fn chief_spec() -> ScenarioSpec {
    ScenarioSpec::new(
        "A new chat keeps the Chief model and effort",
        FixtureKind::ChiefModelInheritance,
        p6_items(),
        Rule::Inheritance,
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::wait_for(OLD),
        ],
        CacheMode::Cold,
    )
}

#[test]
fn p6_fixtures_accept_their_rules_and_reject_other_rules_and_shapes() {
    assert_eq!(inbox_spec().validate(), Ok(()));
    assert_eq!(chief_spec().validate(), Ok(()));
    // A fixture only accepts its matching domain rule.
    let mut wrong = inbox_spec();
    wrong.rule = Rule::Inheritance;
    assert_eq!(wrong.validate(), Err(ScenarioError::RuleFixtureMismatch));
    let mut wrong = chief_spec();
    wrong.rule = Rule::identity();
    assert_eq!(wrong.validate(), Err(ScenarioError::RuleFixtureMismatch));
    let mut wrong = inbox_spec();
    wrong.fixture = FixtureKind::ReviewsSwitchIdentity;
    assert_eq!(wrong.validate(), Err(ScenarioError::RuleFixtureMismatch));
    // A domain rule selects one item and waits for it.
    let mut wrong = inbox_spec();
    wrong.steps = vec![
        ScenarioStep::open(),
        ScenarioStep::select(OLD),
        ScenarioStep::select(NEW),
        ScenarioStep::wait_for(NEW),
    ];
    assert_eq!(
        wrong.validate(),
        Err(ScenarioError::RuleNeedsSelectionAndWait)
    );
}

#[test]
fn p6_fixtures_have_a_low_cost_ceiling_and_bounded_schedules() {
    for fixture in [
        FixtureKind::InboxDraftPreservation,
        FixtureKind::ChiefModelInheritance,
    ] {
        let ceiling = fixture.cost_ceiling();
        assert_eq!(ceiling.max_schedules, 2);
        assert_eq!(ceiling.budget_ms, 30_000);
    }
    assert_eq!(
        FixtureKind::ReviewsSwitchIdentity.cost_ceiling(),
        Budget::default()
    );
    for spec in [inbox_spec(), chief_spec()] {
        let ceiling = spec.fixture.cost_ceiling();
        let schedules = generate_schedules(&spec, &ceiling);
        assert!(!schedules.is_empty());
        assert!(schedules.len() <= 2);
        for schedule in &schedules {
            assert_eq!(spec.validate_schedule_steps(&schedule.steps), Ok(()));
            assert_eq!(schedule.steps, spec.steps);
        }
        // The unseen verification variation uses one item's wait schedule, the opposite cache and
        // timings that are not among the bounded discovery schedules.
        let unseen = unseen_variation(&spec, &schedules[0]).unwrap();
        assert_eq!(unseen.label, "unseen variation");
        assert_ne!(unseen.cache, schedules[0].cache);
        assert!(
            !schedules
                .iter()
                .any(|schedule| schedule.replies == unseen.replies
                    && schedule.cache == unseen.cache
                    && schedule.steps == unseen.steps)
        );
    }
}

#[test]
fn preservation_fails_a_missing_draft_on_a_non_loading_frame() {
    let spec = inbox_spec();
    let schedule = schedule(vec![
        ScenarioStep::open(),
        ScenarioStep::select(NEW),
        ScenarioStep::wait_for(NEW),
    ]);
    let clean = Observation::completed(vec![
        initial(),
        blank_loading(1, 40, NEW),
        completed(2, 120, NEW),
    ]);
    assert_eq!(judge(&spec, &schedule, &clean).verdict, Verdict::Pass);

    // Selecting the chat but returning without the draft body: the heading still names the item,
    // the frame is not loading, and the draft is gone. This is a visible failure, not inconclusive.
    let lost = Observation::completed(vec![
        completed(1, 60, NEW),
        Sample::new(2, 400, "ready").selected(NEW).detail(NEW),
    ]);
    let result = judge(&spec, &schedule, &lost);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::BodyMismatch));
    assert_eq!(result.earliest.as_ref().unwrap().seq, 2);

    // A non-loading frame with the item selected but no detail at all also fails.
    let gone = Observation::completed(vec![
        completed(1, 60, NEW),
        Sample::new(2, 400, "ready").selected(NEW),
    ]);
    let result = judge(&spec, &schedule, &gone);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::DetailMismatch));
}

#[test]
fn inheritance_fails_a_mixed_or_missing_effort() {
    let spec = chief_spec();
    let schedule = schedule(vec![
        ScenarioStep::open(),
        ScenarioStep::select(OLD),
        ScenarioStep::wait_for(OLD),
    ]);
    let clean = Observation::completed(vec![
        labeled_loading(1, 40, OLD, OLD),
        completed(2, 120, OLD),
    ]);
    assert_eq!(judge(&spec, &schedule, &clean).verdict, Verdict::Pass);

    let mixed = Observation::completed(vec![
        completed(1, 60, OLD),
        Sample::new(2, 200, "ready")
            .selected(NEW)
            .detail(NEW)
            .body(OLD),
    ]);
    let result = judge(&spec, &schedule, &mixed);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::BodyMismatch));

    let missing = Observation::completed(vec![
        completed(1, 60, OLD),
        Sample::new(2, 200, "ready").selected(OLD).detail(OLD),
    ]);
    let result = judge(&spec, &schedule, &missing);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::BodyMismatch));
}

#[test]
fn mutation_boundary_evidence_stays_on_the_violating_sample() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    let sample = Sample::new(2, 80, "switching")
        .selected(NEW)
        .detail(OLD)
        .body(OLD)
        .mutation_boundary();
    let wire = serde_json::to_value(&sample).unwrap();
    assert_eq!(wire["mutationBoundary"], true);
    let observation = Observation::completed(vec![ready(1, 60, OLD), sample]);
    let result = judge(&spec, &schedule, &observation);
    assert_eq!(result.verdict, Verdict::Fail);
    assert!(result.earliest.unwrap().mutation_boundary);
}

#[test]
fn unseen_variation_is_distinct_from_every_generated_schedule() {
    let spec = simple_spec();
    let budget = Budget::default();
    let schedules = generate_schedules(&spec, &budget);
    let unseen = unseen_variation(&spec, &schedules[0]).unwrap();
    assert_eq!(unseen.label, "unseen variation");
    assert_eq!(unseen.steps, schedules[0].steps);
    assert_eq!(unseen.cache, schedules[0].cache.toggled());
    assert!(
        schedules
            .iter()
            .all(|schedule| schedule.replies != unseen.replies
                || schedule.cache != unseen.cache
                || schedule.steps != unseen.steps)
    );
}
