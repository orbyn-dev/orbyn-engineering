use std::collections::HashSet;

use super::*;

const OLD: &str = "old";
const NEW: &str = "new";

fn items() -> Vec<ScenarioItem> {
    vec![
        ScenarioItem {
            key: OLD.into(),
            label: "#41".into(),
            title: "Cached review details".into(),
        },
        ScenarioItem {
            key: NEW.into(),
            label: "#42".into(),
            title: "Faster row selection".into(),
        },
    ]
}

fn reviews_spec() -> ScenarioSpec {
    ScenarioSpec::new(
        "Switching reviews keeps the selected row and its details in sync",
        FixtureKind::ReviewsSwitchIdentity,
        items(),
        Rule::identity(),
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::wait_for(OLD),
            ScenarioStep::select(NEW),
        ],
        CacheMode::Cold,
    )
}

fn simple_spec() -> ScenarioSpec {
    ScenarioSpec::new(
        "Switching reviews keeps the selected row and its details in sync",
        FixtureKind::ReviewsSwitchIdentity,
        items(),
        Rule::identity(),
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::select(NEW),
        ],
        CacheMode::Cold,
    )
}

/// Completion rule with two selections so the search dimensions match the
/// identity scenarios; the rule only drops the minimum-selection validation.
fn completion_switch_spec() -> ScenarioSpec {
    ScenarioSpec::new(
        "Switching issues completes the requested issue",
        FixtureKind::IssuesSwitchIdentity,
        items(),
        Rule::Completion,
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::wait_for(OLD),
            ScenarioStep::select(NEW),
        ],
        CacheMode::Cold,
    )
}

fn initial() -> Sample {
    Sample::new(0, 0, "initial")
}

fn ready(seq: u32, t_ms: u64, item: &str) -> Sample {
    Sample::new(seq, t_ms, "ready")
        .selected(item)
        .detail(item)
        .body(item)
        .actions(&[item])
}

fn completed(seq: u32, t_ms: u64, target: &str) -> Sample {
    ready(seq, t_ms, target).completed()
}

fn blank_loading(seq: u32, t_ms: u64, selected: &str) -> Sample {
    Sample::new(seq, t_ms, "loading")
        .selected(selected)
        .loading()
}

fn labeled_loading(seq: u32, t_ms: u64, selected: &str, shown: &str) -> Sample {
    Sample::new(seq, t_ms, "loading")
        .selected(selected)
        .detail(shown)
        .body(shown)
        .loading()
}

fn schedule(steps: Vec<ScenarioStep>) -> Schedule {
    Schedule {
        id: 1,
        label: "test".into(),
        steps,
        cache: CacheMode::Cold,
        replies: Vec::new(),
        seed: 0,
    }
}

fn switch_schedule() -> Schedule {
    schedule(vec![
        ScenarioStep::open(),
        ScenarioStep::select(OLD),
        ScenarioStep::select(NEW),
    ])
}

fn clean_observation(target: &str) -> Observation {
    Observation::completed(vec![
        blank_loading(1, 40, target),
        completed(2, 120, target),
    ])
}

/// A correct final frame after an earlier reply overwrote the target: the
/// requested item completed first, then the earlier item's content appeared
/// under the target selection without a loading transition.
fn stale_observation(target: &str, earlier: &str) -> Observation {
    Observation::completed(vec![
        completed(1, 60, target),
        Sample::new(2, 1500, "ready")
            .selected(target)
            .detail(earlier)
            .body(earlier),
        completed(3, 1620, target),
    ])
}

fn pass_result() -> ScheduleResult {
    ScheduleResult {
        verdict: Verdict::Pass,
        violation: None,
        earliest: None,
        samples: 3,
        completed: true,
        reason: Some("completed".into()),
    }
}

fn fail_result() -> ScheduleResult {
    ScheduleResult {
        verdict: Verdict::Fail,
        violation: Some(ViolationKind::DetailMismatch),
        earliest: Some(
            Sample::new(2, 1500, "ready")
                .selected(NEW)
                .detail(OLD)
                .body(OLD),
        ),
        samples: 3,
        completed: true,
        reason: Some("detail mismatch".into()),
    }
}

fn timed_out_result() -> ScheduleResult {
    ScheduleResult {
        verdict: Verdict::Inconclusive,
        violation: Some(ViolationKind::TimedOut),
        earliest: None,
        samples: 1,
        completed: false,
        reason: Some("timed out".into()),
    }
}

fn passed() -> VersionResult {
    VersionResult::observed(pass_result())
}

fn confirmed_failure() -> VersionResult {
    VersionResult::repeated(fail_result(), Confidence::Repeatable)
}

fn unconfirmed_failure() -> VersionResult {
    VersionResult::observed(fail_result())
}

fn inconclusive_version() -> VersionResult {
    VersionResult::observed(timed_out_result())
}

fn four(
    base: VersionResult,
    a: VersionResult,
    b: VersionResult,
    combined: VersionResult,
) -> FourVersion {
    FourVersion {
        base,
        a,
        b,
        combined,
    }
}

mod compare;
mod explore;
mod fixtures;
mod judge;
mod p6;
mod scenario;
mod shrink;
mod tail;
