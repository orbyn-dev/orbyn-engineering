use super::*;

// ---------------------------------------------------------------------------
// shrink.rs
// ---------------------------------------------------------------------------

pub(super) fn stale_app_run(spec: &ScenarioSpec, schedule: &Schedule) -> ScheduleResult {
    match schedule.target() {
        Some(target) if target == NEW => judge(spec, schedule, &stale_observation(NEW, OLD)),
        Some(target) => judge(spec, schedule, &clean_observation(target)),
        None => judge(spec, schedule, &Observation::completed(Vec::new())),
    }
}

#[test]
fn reduction_can_reach_a_single_selection_and_simpler_holds() {
    let spec = simple_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    let failing = &schedules[0];
    assert_eq!(failing.steps.len(), 3);
    let mut calls = 0u32;
    let mut run = |schedule: &Schedule| {
        calls += 1;
        stale_app_run(&spec, schedule)
    };
    let reduction = reduce(&spec, failing, &mut run);
    assert_eq!(
        reduction.schedule.steps,
        vec![ScenarioStep::open(), ScenarioStep::select(NEW)]
    );
    assert_eq!(reduction.schedule.target(), Some(NEW));
    assert_eq!(reduction.schedule.id, failing.id);
    assert_eq!(reduction.schedule.seed, failing.seed);
    assert_eq!(reduction.schedule.label, failing.label);
    assert_eq!(reduction.steps_removed, 1);
    assert_eq!(reduction.holds_simplified, 1);
    assert_eq!(reduction.attempts, calls);
    assert!(reduction.attempts <= MAX_SHRINK_ATTEMPTS);
    assert!(!reduction.exhausted);
    // Replies are pruned to the items the reduced steps still reference.
    assert_eq!(reduction.schedule.reply_order(), vec![NEW.to_owned()]);
    assert_eq!(reduction.schedule.replies[0].hold_ms, 0);
    // Still fails for the same closure.
    assert_eq!(
        stale_app_run(&spec, &reduction.schedule).verdict,
        Verdict::Fail
    );
}

#[test]
fn reduction_removes_redundant_waits_and_simplifies_holds_but_keeps_the_bug() {
    let spec = reviews_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    let failing = schedules
        .iter()
        .find(|schedule| schedule.label == "reversed replies")
        .unwrap();
    // The simulated bug needs the earlier selection and the new target; waits and
    // holds do not matter, so the search should remove waits and lower holds
    // while keeping both selections.
    let run = |schedule: &Schedule| {
        let selects_old = schedule
            .steps
            .iter()
            .any(|step| matches!(step, ScenarioStep::Select { item } if item == OLD));
        if schedule.target() == Some(NEW) && selects_old {
            judge(&spec, schedule, &stale_observation(NEW, OLD))
        } else {
            let target = schedule.target().unwrap_or(OLD);
            judge(&spec, schedule, &clean_observation(target))
        }
    };
    let reduction = reduce(&spec, failing, run);
    assert_eq!(
        reduction.schedule.steps,
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::select(NEW),
        ]
    );
    assert_eq!(reduction.steps_removed, 1);
    assert_eq!(reduction.holds_simplified, 2);
    assert_eq!(reduction.schedule.target(), Some(NEW));
    for reply in &reduction.schedule.replies {
        assert_eq!(reply.hold_ms, 0);
    }
    assert_eq!(reduction.schedule.label, "reversed replies");
    assert!(reduction.attempts <= MAX_SHRINK_ATTEMPTS);
    assert!(!reduction.exhausted);
}

#[test]
fn reduction_attempt_bound_is_enforced_and_reported() {
    let spec = simple_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    let failing = &schedules[0];
    let run = |schedule: &Schedule| {
        // Every valid candidate fails: the stale frame disagrees whatever the target.
        judge(
            &spec,
            schedule,
            &Observation::completed(vec![
                Sample::new(1, 60, "ready")
                    .selected(NEW)
                    .detail(OLD)
                    .body(OLD),
            ]),
        )
    };
    let reduction = reduce_with_limit(&spec, failing, 2, run);
    assert_eq!(reduction.attempts, 2);
    assert!(reduction.exhausted);
    assert_eq!(
        reduction.schedule.steps,
        vec![ScenarioStep::open(), ScenarioStep::select(NEW)]
    );
    assert_eq!(reduction.schedule.replies[0].hold_ms, HOLD_QUICK_MS);

    // Limit zero still yields the original schedule and reports exhaustion when
    // candidates existed.
    let run = |schedule: &Schedule| stale_app_run(&spec, schedule);
    let unchanged = reduce_with_limit(&spec, failing, 0, run);
    assert_eq!(unchanged.attempts, 0);
    assert!(unchanged.exhausted);
    assert_eq!(unchanged.schedule, *failing);
}

#[test]
fn stability_uses_at_least_three_fresh_repeats_and_classifies_confidence() {
    let spec = simple_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    let failing = &schedules[0];

    let mut seen: Vec<Schedule> = Vec::new();
    let mut run = |schedule: &Schedule| {
        seen.push(schedule.clone());
        stale_app_run(&spec, schedule)
    };
    let stable = stability(&mut run, failing, 1);
    assert_eq!(stable.repeats, 3, "at least three fresh repeats");
    assert_eq!(seen.len(), 3);
    assert!(
        seen.iter().all(|schedule| schedule == failing),
        "the identical schedule is replayed"
    );
    assert_eq!(stable.failures, 3);
    assert_eq!(stable.confidence, Confidence::Repeatable);
    assert_eq!(stable.results.len(), 3);
    assert_eq!(stable.earliest.as_ref().unwrap().seq, 2);
    assert!(
        stable
            .results
            .iter()
            .all(|result| result.verdict == Verdict::Fail)
    );

    // A larger repeat budget is honoured up to the maximum.
    let mut count = 0;
    let many = stability(
        |schedule: &Schedule| {
            count += 1;
            stale_app_run(&spec, schedule)
        },
        failing,
        9,
    );
    assert_eq!(many.repeats, MAX_REPEATS);
    assert_eq!(count, MAX_REPEATS);
    assert_eq!(many.confidence, Confidence::Repeatable);

    // Mixed outcomes are unstable, not a finding.
    let mut verdicts = [Verdict::Fail, Verdict::Pass, Verdict::Fail].into_iter();
    let mixed = stability(
        |schedule: &Schedule| match verdicts.next().unwrap() {
            Verdict::Fail => stale_app_run(&spec, schedule),
            Verdict::Pass => judge(&spec, schedule, &clean_observation(NEW)),
            Verdict::Inconclusive => judge(&spec, schedule, &Observation::timed_out(Vec::new())),
        },
        failing,
        3,
    );
    assert_eq!(mixed.confidence, Confidence::Unstable);
    assert_eq!(mixed.failures, 2);
    assert_eq!(mixed.earliest.as_ref().unwrap().seq, 2);

    // No failure at all is never a pass: inconclusive confidence.
    let passed = stability(
        |schedule: &Schedule| judge(&spec, schedule, &clean_observation(NEW)),
        failing,
        3,
    );
    assert_eq!(passed.confidence, Confidence::Inconclusive);
    assert_eq!(passed.failures, 0);

    let all_inconclusive = stability(
        |schedule: &Schedule| judge(&spec, schedule, &Observation::timed_out(Vec::new())),
        failing,
        3,
    );
    assert_eq!(all_inconclusive.confidence, Confidence::Inconclusive);
    assert_eq!(all_inconclusive.failures, 0);
    assert_eq!(all_inconclusive.earliest, None);
}

#[test]
fn confidence_from_repeats_follows_contract_classes() {
    assert_eq!(Confidence::from_repeats(3, 3), Confidence::Repeatable);
    assert_eq!(Confidence::from_repeats(5, 5), Confidence::Repeatable);
    assert_eq!(Confidence::from_repeats(3, 2), Confidence::Unstable);
    assert_eq!(Confidence::from_repeats(3, 1), Confidence::Unstable);
    assert_eq!(Confidence::from_repeats(3, 0), Confidence::Inconclusive);
    assert_eq!(Confidence::from_repeats(0, 0), Confidence::Inconclusive);
    assert_eq!(Confidence::from_repeats(2, 2), Confidence::Inconclusive);
    assert_eq!(Confidence::from_repeats(2, 1), Confidence::Unstable);

    let stable = Stability::from_results(vec![fail_result(), fail_result(), fail_result()]);
    assert_eq!(stable.confidence, Confidence::Repeatable);
    assert_eq!(stable.repeats, 3);
    assert_eq!(stable.failures, 3);
    assert!(stable.earliest.is_some());
    let unstable = Stability::from_results(vec![fail_result(), pass_result(), fail_result()]);
    assert_eq!(unstable.confidence, Confidence::Unstable);
    let empty = Stability::from_results(Vec::new());
    assert_eq!(empty.confidence, Confidence::Inconclusive);
    assert_eq!(empty.repeats, 0);
    assert_eq!(empty.failures, 0);
}
