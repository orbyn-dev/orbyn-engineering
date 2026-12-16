use super::*;

// ---------------------------------------------------------------------------
// compare.rs
// ---------------------------------------------------------------------------

#[test]
fn four_version_classification_covers_every_outcome() {
    let cases: Vec<(&str, FourVersion, Classification, bool)> = vec![
        (
            "all pass",
            four(passed(), passed(), passed(), passed()),
            Classification::Clean,
            false,
        ),
        (
            "base fails repeatably",
            four(confirmed_failure(), passed(), passed(), passed()),
            Classification::PreExisting,
            false,
        ),
        (
            "base failure wins over other failures",
            four(
                confirmed_failure(),
                confirmed_failure(),
                confirmed_failure(),
                confirmed_failure(),
            ),
            Classification::PreExisting,
            false,
        ),
        (
            "base fails once only",
            four(unconfirmed_failure(), passed(), passed(), passed()),
            Classification::Inconclusive,
            false,
        ),
        (
            "base inconclusive",
            four(inconclusive_version(), passed(), passed(), passed()),
            Classification::Inconclusive,
            false,
        ),
        (
            "A fails repeatably",
            four(passed(), confirmed_failure(), passed(), confirmed_failure()),
            Classification::InvestigateA,
            false,
        ),
        (
            "B fails repeatably",
            four(passed(), passed(), confirmed_failure(), confirmed_failure()),
            Classification::InvestigateB,
            false,
        ),
        (
            "both changes fail on their own",
            four(passed(), confirmed_failure(), confirmed_failure(), passed()),
            Classification::InvestigateBoth,
            false,
        ),
        (
            "A fails and B is inconclusive",
            four(
                passed(),
                confirmed_failure(),
                inconclusive_version(),
                inconclusive_version(),
            ),
            Classification::InvestigateA,
            false,
        ),
        (
            "combined-only repeatable failure",
            four(passed(), passed(), passed(), confirmed_failure()),
            Classification::Interaction,
            true,
        ),
        (
            "combined-only single failure",
            four(passed(), passed(), passed(), unconfirmed_failure()),
            Classification::Inconclusive,
            false,
        ),
        (
            "combined inconclusive",
            four(passed(), passed(), passed(), inconclusive_version()),
            Classification::Inconclusive,
            false,
        ),
        (
            "A fails once while combined fails repeatably",
            four(
                passed(),
                unconfirmed_failure(),
                passed(),
                confirmed_failure(),
            ),
            Classification::Inconclusive,
            false,
        ),
        (
            "B inconclusive while combined fails repeatably",
            four(
                passed(),
                passed(),
                inconclusive_version(),
                confirmed_failure(),
            ),
            Classification::Inconclusive,
            false,
        ),
    ];
    for (name, versions, expected, interaction) in cases {
        let report = compare_versions(&versions);
        assert_eq!(report.classification, expected, "case: {name}");
        assert_eq!(report.interaction_claim(), interaction, "case: {name}");
        assert!(!report.reason.is_empty(), "case: {name}");
    }

    // A pass whose repeats were unstable is not a confirmed pass.
    let contradictory = VersionResult::repeated(pass_result(), Confidence::Unstable);
    let report = compare_versions(&four(
        passed(),
        contradictory,
        passed(),
        confirmed_failure(),
    ));
    assert_eq!(report.statuses.a, VersionStatus::Inconclusive);
    assert_eq!(report.classification, Classification::Inconclusive);

    let clean = compare_versions(&four(passed(), passed(), passed(), passed()));
    assert_eq!(
        clean.statuses,
        VersionStatuses {
            base: VersionStatus::Pass,
            a: VersionStatus::Pass,
            b: VersionStatus::Pass,
            combined: VersionStatus::Pass,
        }
    );
    let interaction = compare_versions(&four(passed(), passed(), passed(), confirmed_failure()));
    assert_eq!(
        interaction.statuses.combined,
        VersionStatus::ConfirmedFailure
    );
    assert!(interaction.reason.contains("this schedule only"));
}

#[test]
fn pair_selection_keeps_only_relevant_overlaps_and_is_never_exhaustive() {
    let candidates = vec![
        CandidateChange {
            id: "bot-a".into(),
            paths: vec!["web/src/reviews/List.tsx".into(), "Cargo.lock".into()],
            behaviors: vec!["reviews.identity".into()],
        },
        CandidateChange {
            id: "bot-b".into(),
            paths: vec!["web/src/reviews/Detail.tsx".into(), "Cargo.lock".into()],
            behaviors: vec!["reviews.identity".into(), "reviews.cache".into()],
        },
        CandidateChange {
            id: "bot-c".into(),
            paths: vec!["web/src/issues/List.tsx".into()],
            behaviors: vec!["issues.identity".into()],
        },
        CandidateChange {
            id: "bot-d".into(),
            paths: vec!["web/src/reviews/Detail.tsx".into()],
            behaviors: vec!["reviews.layout".into()],
        },
        CandidateChange {
            id: "bot-e".into(),
            paths: vec!["Cargo.lock".into()],
            behaviors: vec!["docs".into()],
        },
        CandidateChange {
            id: "bot-f".into(),
            paths: vec!["Cargo.lock".into()],
            behaviors: vec!["ci".into()],
        },
    ];
    let selection = select_pairs(&candidates, 8);
    assert_eq!(selection.candidates, 6);
    assert_eq!(selection.overlapping_pairs, 2);
    assert_eq!(selection.skipped_unrelated, 13);
    assert!(!selection.truncated);
    assert!(
        !selection.exhaustive,
        "relevance filtering is never an exhaustive sweep"
    );
    assert_eq!(
        selection
            .pairs
            .iter()
            .map(|pair| (pair.a.as_str(), pair.b.as_str()))
            .collect::<Vec<_>>(),
        vec![("bot-a", "bot-b"), ("bot-b", "bot-d")]
    );
    let behavior_pair = &selection.pairs[0];
    assert_eq!(
        behavior_pair.shared_behaviors,
        vec!["reviews.identity".to_owned()]
    );
    assert_eq!(
        behavior_pair.shared_paths,
        Vec::<String>::new(),
        "lockfile overlap is not shared behavior"
    );
    assert_eq!(behavior_pair.score, 2);
    assert!(behavior_pair.reason.contains("shared behavior"));
    let path_pair = &selection.pairs[1];
    assert_eq!(path_pair.shared_behaviors, Vec::<String>::new());
    assert_eq!(
        path_pair.shared_paths,
        vec!["web/src/reviews/Detail.tsx".to_owned()]
    );
    assert_eq!(path_pair.score, 1);
    assert!(path_pair.reason.contains("shared path"));

    // Reversed input order yields the same deterministic selection.
    let mut reversed = candidates.clone();
    reversed.reverse();
    assert_eq!(select_pairs(&reversed, 8).pairs, selection.pairs);

    // The cap truncates and reports it; nothing is exhaustive.
    let capped = select_pairs(&candidates, 1);
    assert_eq!(capped.pairs.len(), 1);
    assert_eq!(capped.overlapping_pairs, 2);
    assert!(capped.truncated);
    assert!(!capped.exhaustive);
    let zero = select_pairs(&candidates, 0);
    assert!(zero.pairs.is_empty());
    assert!(zero.truncated);
    let over = select_pairs(&candidates, usize::MAX);
    assert_eq!(over.pairs.len(), selection.pairs.len());
    assert!(!over.truncated);

    // Duplicate and empty ids are ignored; a single candidate has no pairs.
    let mut duplicated = candidates.clone();
    duplicated.push(candidates[0].clone());
    duplicated.push(CandidateChange {
        id: "  ".into(),
        paths: vec!["x".into()],
        behaviors: vec![],
    });
    assert_eq!(select_pairs(&duplicated, 8).pairs, selection.pairs);
    let solo = select_pairs(&candidates[..1], 8);
    assert_eq!(solo.candidates, 1);
    assert_eq!(solo.overlapping_pairs, 0);
    assert_eq!(solo.skipped_unrelated, 0);
    assert!(!solo.exhaustive);
}

fn blank_panel_run() -> FixRun {
    FixRun {
        label: "blank panel".into(),
        observation: Observation::completed(vec![
            initial(),
            blank_loading(1, 40, NEW),
            completed(2, 120, NEW),
        ]),
    }
}

fn labeled_previous_run() -> FixRun {
    FixRun {
        label: "labeled previous".into(),
        observation: Observation::completed(vec![
            initial(),
            labeled_loading(1, 40, NEW, OLD),
            completed(2, 120, NEW),
        ]),
    }
}

#[test]
fn a_decision_is_needed_when_two_valid_fixes_differ_observably() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    let report = decision_needed(
        &spec,
        &schedule,
        &blank_panel_run(),
        &labeled_previous_run(),
    );
    assert_eq!(report.outcome, DecisionOutcome::Needed);
    assert!(report.is_needed());
    let question = report
        .question
        .as_ref()
        .expect("a paired replay is offered");
    assert_eq!(question.schedule_id, schedule.id);
    assert_eq!(question.target, NEW);
    assert_eq!(question.first.label, "blank panel");
    assert_eq!(question.second.label, "labeled previous");
    assert_eq!(question.difference.index, 1);
    let first_frame = question.difference.first.as_ref().unwrap();
    let second_frame = question.difference.second.as_ref().unwrap();
    assert_eq!(first_frame.selected.as_deref(), Some(NEW));
    assert_eq!(first_frame.detail, None);
    assert!(first_frame.loading);
    assert_eq!(second_frame.selected.as_deref(), Some(NEW));
    assert_eq!(second_frame.detail.as_deref(), Some(OLD));
    assert_eq!(second_frame.body.as_deref(), Some(OLD));
    assert!(second_frame.actions.is_empty());
    assert!(second_frame.loading);
    assert_eq!(question.first.frames.len(), 3);
    assert_eq!(question.second.frames.len(), 3);

    // Symmetric: swapping the fixes swaps the sides, not the outcome.
    let swapped = decision_needed(
        &spec,
        &schedule,
        &labeled_previous_run(),
        &blank_panel_run(),
    );
    assert_eq!(swapped.outcome, DecisionOutcome::Needed);
    let swapped_question = swapped.question.unwrap();
    assert_eq!(swapped_question.first.label, "labeled previous");
    assert_eq!(swapped_question.second.label, "blank panel");
    assert_eq!(swapped_question.difference.index, 1);

    // The same difference is a question under the completion rule too.
    let mut completion = simple_spec();
    completion.rule = Rule::Completion;
    assert_eq!(
        judge(&completion, &schedule, &blank_panel_run().observation).verdict,
        Verdict::Pass
    );
    assert_eq!(
        judge(&completion, &schedule, &labeled_previous_run().observation).verdict,
        Verdict::Pass
    );
    assert_eq!(
        decision_needed(
            &completion,
            &schedule,
            &blank_panel_run(),
            &labeled_previous_run()
        )
        .outcome,
        DecisionOutcome::Needed
    );
}

#[test]
fn timing_and_metadata_differences_are_not_observable() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    let fast = FixRun {
        label: "fast".into(),
        observation: Observation::completed(vec![
            Sample::new(0, 0, "initial"),
            Sample::new(1, 20, "loading").selected(NEW).loading(),
            completed(2, 60, NEW),
        ]),
    };
    let slow = FixRun {
        label: "slow".into(),
        observation: Observation::completed(vec![
            Sample::new(0, 0, "paint"),
            Sample::new(1, 400, "checking").selected(NEW).loading(),
            // A repeated identical visible state is folded, not a difference.
            Sample::new(2, 900, "checking").selected(NEW).loading(),
            completed(3, 1500, NEW),
        ]),
    };
    let report = decision_needed(&spec, &schedule, &fast, &slow);
    assert_eq!(report.outcome, DecisionOutcome::NoObservableDifference);
    assert!(report.question.is_none());

    // Timing and phase names are not observable differences: only visible state counts.
    let actions_a = FixRun {
        label: "actions a".into(),
        observation: Observation::completed(vec![
            Sample::new(1, 40, "ready")
                .selected(NEW)
                .detail(NEW)
                .body(NEW)
                .actions(&[NEW]),
            completed(2, 120, NEW),
        ]),
    };
    let actions_b = FixRun {
        label: "actions b".into(),
        observation: Observation::completed(vec![
            Sample::new(1, 41, "settled")
                .selected(NEW)
                .detail(NEW)
                .body(NEW)
                .actions(&[NEW]),
            completed(2, 121, NEW),
        ]),
    };
    assert_eq!(
        decision_needed(&spec, &schedule, &actions_a, &actions_b).outcome,
        DecisionOutcome::NoObservableDifference
    );

    // A genuinely different visible state is still observable.
    let enabled_vs_disabled = FixRun {
        label: "disabled actions".into(),
        observation: Observation::completed(vec![
            Sample::new(1, 40, "ready")
                .selected(NEW)
                .detail(NEW)
                .body(NEW),
            completed(2, 120, NEW),
        ]),
    };
    let enabled = FixRun {
        label: "enabled actions".into(),
        observation: Observation::completed(vec![
            Sample::new(1, 40, "ready")
                .selected(NEW)
                .detail(NEW)
                .body(NEW)
                .actions(&[NEW]),
            completed(2, 120, NEW),
        ]),
    };
    let report = decision_needed(&spec, &schedule, &enabled_vs_disabled, &enabled);
    assert_eq!(report.outcome, DecisionOutcome::Needed);
    assert_eq!(report.question.as_ref().unwrap().difference.index, 0);
}

#[test]
fn policy_or_invalid_fixes_skip_the_question() {
    let spec = simple_spec();
    let schedule = switch_schedule();

    // One fix violates the rule (enabled actions on the previous item while the
    // new row is selected): the policy resolves the difference.
    let invalid = FixRun {
        label: "enabled previous actions".into(),
        observation: Observation::completed(vec![
            Sample::new(1, 40, "loading")
                .selected(NEW)
                .detail(OLD)
                .body(OLD)
                .actions(&[OLD])
                .loading(),
            completed(2, 120, NEW),
        ]),
    };
    let report = decision_needed(&spec, &schedule, &blank_panel_run(), &invalid);
    assert_eq!(report.outcome, DecisionOutcome::ResolvedByPolicy);
    assert!(report.question.is_none());
    assert!(report.reason.contains("blank panel"));
    assert!(report.reason.contains("enabled previous actions"));
    let reversed = decision_needed(&spec, &schedule, &invalid, &blank_panel_run());
    assert_eq!(reversed.outcome, DecisionOutcome::ResolvedByPolicy);

    // Neither fix is valid: repair them instead of asking the person.
    let invalid_two = FixRun {
        label: "stale detail".into(),
        observation: stale_observation(NEW, OLD),
    };
    let report = decision_needed(&spec, &schedule, &invalid, &invalid_two);
    assert_eq!(report.outcome, DecisionOutcome::NeitherValid);
    assert!(report.question.is_none());

    // Incomplete evidence never becomes a question.
    let timed_out = FixRun {
        label: "timed out".into(),
        observation: Observation::timed_out(vec![blank_loading(1, 40, NEW)]),
    };
    let report = decision_needed(&spec, &schedule, &blank_panel_run(), &timed_out);
    assert_eq!(report.outcome, DecisionOutcome::Inconclusive);
    assert!(report.question.is_none());
}

#[test]
fn visible_trace_orders_by_sequence_and_folds_repeats() {
    let observation = Observation::completed(vec![
        completed(3, 300, NEW),
        blank_loading(1, 40, NEW),
        blank_loading(2, 80, NEW),
    ]);
    let trace = visible_trace(&observation);
    assert_eq!(trace.len(), 2);
    assert!(trace[0].loading);
    assert_eq!(trace[0].selected.as_deref(), Some(NEW));
    assert_eq!(trace[1].selected.as_deref(), Some(NEW));
    assert_eq!(trace[1].detail.as_deref(), Some(NEW));
    assert!(!trace[1].loading);

    let with_actions = visible_trace(&Observation::completed(vec![
        Sample::new(1, 10, "ready")
            .selected(NEW)
            .detail(NEW)
            .body(NEW)
            .actions(&["b", "a", "b", " "]),
    ]));
    assert_eq!(
        with_actions[0].actions,
        vec!["a".to_owned(), "b".to_owned()]
    );
}

#[test]
fn overlong_visible_traces_are_inconclusive_instead_of_an_unbounded_question() {
    let spec = simple_spec();
    let schedule = switch_schedule();
    let mut frames = Vec::new();
    let mut seq = 0u32;
    // Both a blank panel and the previous item clearly labelled pass while loading; alternating
    // them creates many distinct visible states without a rule violation.
    for _ in 0..70 {
        frames.push(blank_loading(seq, u64::from(seq) * 16, NEW));
        seq += 1;
        frames.push(labeled_loading(seq, u64::from(seq) * 16, NEW, OLD));
        seq += 1;
    }
    frames.push(completed(seq, u64::from(seq) * 16, NEW));
    let first = FixRun {
        label: "Blank while loading".into(),
        observation: Observation::completed(frames),
    };
    let second = FixRun {
        label: "Keep #41, labelled".into(),
        observation: Observation::completed(vec![blank_loading(0, 0, NEW), completed(1, 100, NEW)]),
    };
    let report = decision_needed(&spec, &schedule, &first, &second);
    assert_eq!(report.outcome, DecisionOutcome::Inconclusive);
    assert!(report.question.is_none());
    assert!(report.reason.contains("bounded"), "{}", report.reason);
}
