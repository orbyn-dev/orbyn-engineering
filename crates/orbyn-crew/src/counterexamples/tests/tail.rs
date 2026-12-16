use super::shrink::stale_app_run;
use super::*;

// ---------------------------------------------------------------------------
// End-to-end mechanism proof at the pure-engine level
// ---------------------------------------------------------------------------

#[test]
fn mechanism_proof_frame_check_catches_a_transient_defect_missed_by_the_final_state() {
    let spec = reviews_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    let reversed = schedules
        .iter()
        .find(|schedule| schedule.label == "reversed replies")
        .unwrap();
    assert!(
        reversed
            .replies
            .iter()
            .all(|reply| reply.hold_ms < spec.budget.budget_ms)
    );

    // The app completes #42, then the late #41 reply overwrites the body under the
    // #42 selection, then #42 settles again. The final frame is correct.
    let observation = Observation::completed(vec![
        initial(),
        ready(1, 60, OLD),
        completed(2, 80, NEW),
        // The transient: selected #42, detail/body still labeled #41, no loading.
        Sample::new(3, 1500, "ready")
            .selected(NEW)
            .detail(OLD)
            .body(OLD),
        // Recovery / final content is correct.
        completed(4, 1620, NEW),
    ]);
    let result = judge(&spec, reversed, &observation);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.violation, Some(ViolationKind::DetailMismatch));
    assert_eq!(result.earliest.as_ref().unwrap().seq, 3);
    assert_eq!(result.earliest.as_ref().unwrap().t_ms, 1500);

    // A final-state-only check sees only the last frame, which is consistent.
    let final_only = Observation::completed(vec![observation.samples.last().unwrap().clone()]);
    // Judging the whole run with the same frames still catches it; inspecting the
    // final frame alone would pass. The rule is deliberately frame-aware.
    assert_eq!(final_only.samples.len(), 1);
    assert_eq!(final_only.samples[0].selected.as_deref(), Some(NEW));
    assert_eq!(final_only.samples[0].detail.as_deref(), Some(NEW));

    // The valid slow-loading control passes.
    let slow = schedules
        .iter()
        .find(|schedule| schedule.label == "slow target reply")
        .unwrap();
    let valid = Observation::completed(vec![
        initial(),
        ready(1, 60, OLD),
        labeled_loading(2, 500, NEW, OLD),
        blank_loading(3, 1000, NEW),
        completed(4, 1500, NEW),
    ]);
    assert_eq!(judge(&spec, slow, &valid).verdict, Verdict::Pass);
}

#[test]
fn explore_judge_shrink_stability_pipeline_is_deterministic() {
    let spec = simple_spec();
    let run_once = || {
        let schedules = generate_schedules(&spec, &spec.budget);
        let reversed = schedules
            .iter()
            .find(|schedule| schedule.label == "reversed replies")
            .unwrap()
            .clone();
        let initial_result = judge(&spec, &reversed, &stale_observation(NEW, OLD));
        assert_eq!(initial_result.verdict, Verdict::Fail);
        let mut closure = |schedule: &Schedule| stale_app_run(&spec, schedule);
        let reduction = reduce(&spec, &reversed, &mut closure);
        let mut repeats = 0;
        let evidence = stability(
            |schedule: &Schedule| {
                repeats += 1;
                stale_app_run(&spec, schedule)
            },
            &reduction.schedule,
            3,
        );
        (reversed, reduction, evidence, repeats)
    };
    let (reversed_a, reduction_a, evidence_a, repeats_a) = run_once();
    let (reversed_b, reduction_b, evidence_b, repeats_b) = run_once();
    assert_eq!(reversed_a, reversed_b);
    assert_eq!(reduction_a, reduction_b);
    assert_eq!(evidence_a, evidence_b);
    assert_eq!(repeats_a, 3);
    assert_eq!(repeats_b, 3);
    assert_eq!(evidence_a.confidence, Confidence::Repeatable);
    assert_eq!(evidence_a.failures, 3);
    assert_eq!(reduction_a.schedule.target(), Some(NEW));
    assert_eq!(
        reduction_a.schedule.steps,
        vec![ScenarioStep::open(), ScenarioStep::select(NEW)]
    );
}
