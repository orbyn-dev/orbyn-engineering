use orbyn_contracts::{
    CounterexampleFixture, CounterexampleSample, RunnerReply, ScenarioCache, ScenarioItem,
    ScenarioRule, ScenarioSpec, ScenarioStep, ScheduleOutcome, ViolationKind,
};

use super::*;

fn spec() -> ScenarioSpec {
    ScenarioSpec {
        fixture: CounterexampleFixture::ReviewsSwitchIdentity,
        items: vec![
            ScenarioItem {
                key: "old".into(),
                label: "#41".into(),
                title: "First layer".into(),
            },
            ScenarioItem {
                key: "new".into(),
                label: "#42".into(),
                title: "Second layer".into(),
            },
        ],
        rule: ScenarioRule::Identity,
        steps: vec![
            ScenarioStep::Open,
            ScenarioStep::Select { item: "old".into() },
            ScenarioStep::Select { item: "new".into() },
        ],
        cache: ScenarioCache::Cold,
    }
}

fn sample(
    seq: u32,
    selected: &str,
    detail: Option<&str>,
    body: Option<&str>,
    actions: &[&str],
    loading: bool,
    completed: bool,
) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: if loading {
            "loading".into()
        } else {
            "settled".into()
        },
        selected: Some(selected.into()),
        detail: detail.map(str::to_owned),
        body: body.map(str::to_owned),
        actions: actions.iter().map(|action| (*action).to_owned()).collect(),
        loading,
        completed,
    }
}

#[test]
fn schedules_are_bounded_deterministic_and_vary_order_cache_and_return() {
    let spec = spec();
    let planned = generate_schedules(&spec, Budget::default());
    assert!(!planned.is_empty());
    assert!(planned.len() <= DEFAULT_MAX_SCHEDULES as usize);
    // Deterministic and deduplicated.
    assert_eq!(planned, generate_schedules(&spec, Budget::default()));
    let keys: std::collections::HashSet<String> =
        planned.iter().map(PlannedSchedule::key).collect();
    assert_eq!(keys.len(), planned.len());
    // Reply ordering varies: one schedule releases the target first and the first selection last.
    let reverse = planned
        .iter()
        .find(|schedule| schedule.label == "first reply last")
        .expect("reverse schedule");
    assert_eq!(reverse.reply_order(), vec!["new", "old"]);
    let in_order = planned
        .iter()
        .find(|schedule| schedule.label == "in order")
        .expect("nominal schedule");
    assert_eq!(in_order.cache, ScenarioCache::Cold);
    assert!(
        planned
            .iter()
            .any(|schedule| schedule.cache == ScenarioCache::Warm)
    );
    assert!(planned.iter().any(|schedule| schedule.steps.len() == 4
        && matches!(schedule.steps.last(), Some(ScenarioStep::Select { item }) if item == "old")));
    // The budget bounds the plan.
    let small = generate_schedules(
        &spec,
        Budget {
            max_schedules: 2,
            ..Budget::default()
        },
    );
    assert_eq!(small.len(), 2);
    // Each schedule maps to the wire schedule.
    assert_eq!(reverse.to_runner().replies.len(), 2);
    assert!(reverse.to_runner().steps.starts_with(&[ScenarioStep::Open]));
}

#[test]
fn a_transient_mismatch_fails_even_when_the_final_state_is_correct() {
    let frames = vec![
        sample(1, "old", Some("old"), Some("old"), &[], false, false),
        // The header moved to the new item, the body is still the old one.
        sample(2, "new", Some("new"), Some("old"), &[], true, false),
        sample(3, "new", Some("new"), Some("new"), &["new"], false, true),
    ];
    let verdict = judge(&spec(), &frames, true, 120);
    assert_eq!(verdict.outcome, ScheduleOutcome::Fail);
    assert_eq!(verdict.violation, Some(ViolationKind::BodyMismatch));
    assert_eq!(verdict.earliest.as_ref().unwrap().seq, 2);
    assert!(verdict.completed, "the final state was correct");
}

#[test]
fn legitimate_loading_states_pass_and_empty_or_wrong_states_fail() {
    // Blank panel while the selected item loads, then the requested content appears.
    let blank = vec![
        sample(1, "old", Some("old"), Some("old"), &[], false, false),
        sample(2, "new", None, None, &[], true, false),
        sample(3, "new", Some("new"), Some("new"), &["new"], false, true),
    ];
    assert_eq!(
        judge(&spec(), &blank, true, 80).outcome,
        ScheduleOutcome::Pass
    );
    // The previous review stays visible with its own heading and body and no enabled actions.
    let previous = vec![
        sample(1, "old", Some("old"), Some("old"), &[], false, false),
        sample(2, "new", Some("old"), Some("old"), &[], true, false),
        sample(3, "new", Some("new"), Some("new"), &["new"], false, true),
    ];
    assert_eq!(
        judge(&spec(), &previous, true, 80).outcome,
        ScheduleOutcome::Pass
    );
    // An empty page never passes.
    let empty = vec![sample(1, "new", None, None, &[], true, false)];
    let verdict = judge(&spec(), &empty, false, 80);
    assert_eq!(verdict.outcome, ScheduleOutcome::Fail);
    assert_eq!(verdict.violation, Some(ViolationKind::NotCompleted));
    // An enabled action on the previous review while another row is selected is not valid loading.
    let actions = vec![
        sample(1, "new", Some("old"), Some("old"), &["old"], true, false),
        sample(2, "new", Some("new"), Some("new"), &["new"], false, true),
    ];
    assert_eq!(
        judge(&spec(), &actions, true, 80).violation,
        Some(ViolationKind::ActionMismatch)
    );
    // A selected row and a shown detail that disagree outside loading is a mismatch.
    let stale = vec![
        sample(1, "new", Some("old"), Some("old"), &[], false, false),
        sample(2, "new", Some("new"), Some("new"), &["new"], false, true),
    ];
    assert_eq!(
        judge(&spec(), &stale, true, 80).violation,
        Some(ViolationKind::DetailMismatch)
    );
    // An observer that reports nothing is inconclusive, never a pass.
    assert_eq!(
        judge(&spec(), &[], false, 80).outcome,
        ScheduleOutcome::Inconclusive
    );
}

#[test]
fn reduction_candidates_are_smallest_first_bounded_and_runnable() {
    let spec = spec();
    let failing = generate_schedules(&spec, Budget::default())
        .into_iter()
        .find(|schedule| schedule.label == "first reply last")
        .unwrap();
    let candidates = reduction_candidates(&spec, &failing, 10);
    assert!(!candidates.is_empty());
    assert!(candidates.len() <= MAX_REDUCTION_CANDIDATES);
    assert!(
        candidates
            .iter()
            .all(|candidate| matches!(candidate.steps.first(), Some(ScenarioStep::Open)))
    );
    // The smallest runnable select comes before any larger reduction.
    let smallest = candidates
        .iter()
        .map(|candidate| candidate.steps.len())
        .min()
        .unwrap();
    assert_eq!(
        candidates.first().map(|candidate| candidate.steps.len()),
        Some(smallest)
    );
    let keys: std::collections::HashSet<String> =
        candidates.iter().map(PlannedSchedule::key).collect();
    assert_eq!(keys.len(), candidates.len());
    // Dropping the earlier selection still keeps the requested target.
    assert!(candidates.iter().any(|candidate| {
        candidate
            .steps
            .iter()
            .any(|step| matches!(step, ScenarioStep::Select { item } if item == "new"))
            && candidate.steps.len() <= 3
    }));
}

#[test]
fn four_version_classification_is_honest_about_base_failures_and_missing_evidence() {
    use FourVersionClass as Class;
    use ScheduleOutcome as Out;
    assert_eq!(
        classify_four(Out::Pass, Out::Pass, Out::Pass, Out::Pass),
        Class::Clean
    );
    assert_eq!(
        classify_four(Out::Pass, Out::Pass, Out::Pass, Out::Fail),
        Class::Interaction
    );
    assert_eq!(
        classify_four(Out::Fail, Out::Pass, Out::Pass, Out::Fail),
        Class::PreExisting
    );
    assert_eq!(
        classify_four(Out::Pass, Out::Fail, Out::Pass, Out::Pass),
        Class::InvestigateA
    );
    assert_eq!(
        classify_four(Out::Pass, Out::Pass, Out::Fail, Out::Fail),
        Class::InvestigateB
    );
    assert_eq!(
        classify_four(Out::Pass, Out::Fail, Out::Fail, Out::Fail),
        Class::InvestigateBoth
    );
    assert_eq!(
        classify_four(Out::Inconclusive, Out::Pass, Out::Pass, Out::Pass),
        Class::Inconclusive
    );
    assert_eq!(
        classify_four(Out::Pass, Out::Pass, Out::Pass, Out::Inconclusive),
        Class::Inconclusive
    );
    assert_eq!(
        classify_four(Out::Pass, Out::Inconclusive, Out::Pass, Out::Pass),
        Class::Inconclusive
    );
}

#[test]
fn only_overlapping_changes_are_paired_and_only_observable_differences_need_a_decision() {
    let review = ChangeScope {
        paths: vec!["web/src/features/pulls/detail".into()],
        behaviors: vec!["reviews.switch-identity".into()],
    };
    let render = ChangeScope {
        paths: vec!["web/src/features/pulls/detail/PullDetail.tsx".into()],
        behaviors: vec![],
    };
    let unrelated = ChangeScope {
        paths: vec!["crates/orbyn-core/src/crew".into()],
        behaviors: vec!["issues.switch-identity".into()],
    };
    assert!(pairs_relevant(&review, &render));
    assert!(!pairs_relevant(&review, &unrelated));
    let changes = vec![review, render, unrelated];
    assert_eq!(candidate_pairs(&changes, 8), vec![(0, 1)]);
    // Never more than the limit, even with many relevant changes.
    let many = vec![
        ChangeScope {
            paths: vec!["web/src/features/pulls".into()],
            behaviors: vec![],
        },
        ChangeScope {
            paths: vec!["web/src/features/pulls/detail".into()],
            behaviors: vec![],
        },
        ChangeScope {
            paths: vec!["web/src/features/pulls/detail/PullDetail.tsx".into()],
            behaviors: vec![],
        },
    ];
    assert_eq!(candidate_pairs(&many, 1).len(), 1);

    let blank = vec![
        sample(1, "new", None, None, &[], true, false),
        sample(2, "new", Some("new"), Some("new"), &["new"], false, true),
    ];
    let previous = vec![
        sample(1, "new", Some("old"), Some("old"), &[], true, false),
        sample(2, "new", Some("new"), Some("new"), &["new"], false, true),
    ];
    assert_eq!(first_divergence(&blank, &blank), None);
    assert_eq!(first_divergence(&blank, &previous), Some(0));
    assert!(decision_needed(true, true, &blank, &previous, false));
    assert!(!decision_needed(true, true, &blank, &previous, true));
    assert!(!decision_needed(true, false, &blank, &previous, false));
    assert!(!decision_needed(true, true, &blank, &blank, false));
}
