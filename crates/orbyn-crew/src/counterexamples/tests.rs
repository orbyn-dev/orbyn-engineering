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

// ---------------------------------------------------------------------------
// scenario.rs
// ---------------------------------------------------------------------------

#[test]
fn valid_scenarios_and_fixture_ids_are_stable() {
    for spec in [reviews_spec(), simple_spec(), completion_switch_spec()] {
        assert_eq!(spec.validate(), Ok(()));
    }
    let completion = ScenarioSpec::new(
        "Opening an issue shows its details",
        FixtureKind::IssuesSwitchIdentity,
        items(),
        Rule::Completion,
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::wait_for(OLD),
        ],
        CacheMode::Cold,
    );
    assert_eq!(completion.validate(), Ok(()));
    assert_eq!(
        FixtureKind::ReviewsSwitchIdentity.id(),
        "reviews.switch-identity.v1"
    );
    assert_eq!(
        FixtureKind::IssuesSwitchIdentity.id(),
        "issues.switch-identity.v1"
    );
    assert_eq!(
        FixtureKind::ReviewsSwitchIdentity.name(),
        "reviews.switch-identity"
    );
    assert_eq!(FixtureKind::IssuesSwitchIdentity.version(), "1");
    assert_eq!(
        FixtureKind::parse("reviews.switch-identity.v1"),
        Some(FixtureKind::ReviewsSwitchIdentity)
    );
    assert_eq!(
        FixtureKind::parse("issuesSwitchIdentity"),
        Some(FixtureKind::IssuesSwitchIdentity)
    );
    assert_eq!(FixtureKind::parse("unknown"), None);
}

#[test]
fn scenario_validation_rejects_out_of_bound_shapes() {
    let base = simple_spec();
    let cases: Vec<(ScenarioSpec, ScenarioError)> = vec![
        (
            ScenarioSpec {
                title: " ".into(),
                ..base.clone()
            },
            ScenarioError::Title("is empty"),
        ),
        (
            ScenarioSpec {
                title: "x".repeat(TITLE_MAX_CHARS + 1),
                ..base.clone()
            },
            ScenarioError::Title("is too long"),
        ),
        (
            ScenarioSpec {
                title: "line\nbreak".into(),
                ..base.clone()
            },
            ScenarioError::Title("contains a control character"),
        ),
        (
            ScenarioSpec {
                title: "token sk-abcdefghijklmnopqrstuvwxyz1234567890".into(),
                ..base.clone()
            },
            ScenarioError::Title("looks like a secret or credential"),
        ),
        (
            ScenarioSpec {
                items: items()[..1].to_vec(),
                ..base.clone()
            },
            ScenarioError::ItemCount(1),
        ),
        (
            ScenarioSpec {
                items: (0..5)
                    .map(|index| ScenarioItem {
                        key: format!("k{index}"),
                        label: format!("#{index}"),
                        title: "Item".into(),
                    })
                    .collect(),
                ..base.clone()
            },
            ScenarioError::ItemCount(5),
        ),
        (
            ScenarioSpec {
                items: vec![
                    ScenarioItem {
                        key: "Old".into(),
                        label: "#41".into(),
                        title: "One".into(),
                    },
                    items()[1].clone(),
                ],
                ..base.clone()
            },
            ScenarioError::ItemKey {
                index: 0,
                reason: "uses unsupported characters",
            },
        ),
        (
            ScenarioSpec {
                items: vec![
                    ScenarioItem {
                        key: "k".repeat(ITEM_KEY_MAX_CHARS + 1),
                        label: "#41".into(),
                        title: "One".into(),
                    },
                    items()[1].clone(),
                ],
                ..base.clone()
            },
            ScenarioError::ItemKey {
                index: 0,
                reason: "is too long",
            },
        ),
        (
            ScenarioSpec {
                items: vec![items()[0].clone(), items()[0].clone()],
                ..base.clone()
            },
            ScenarioError::ItemKeyDuplicate("old".into()),
        ),
        (
            ScenarioSpec {
                items: vec![
                    ScenarioItem {
                        key: "old".into(),
                        label: " ".into(),
                        title: "One".into(),
                    },
                    items()[1].clone(),
                ],
                ..base.clone()
            },
            ScenarioError::ItemText {
                index: 0,
                field: "label",
                reason: "is empty",
            },
        ),
        (
            ScenarioSpec {
                items: vec![
                    ScenarioItem {
                        key: "old".into(),
                        label: "#41".into(),
                        title: "x".repeat(ITEM_TEXT_MAX_CHARS + 1),
                    },
                    items()[1].clone(),
                ],
                ..base.clone()
            },
            ScenarioError::ItemText {
                index: 0,
                field: "title",
                reason: "is too long",
            },
        ),
        (
            ScenarioSpec {
                steps: Vec::new(),
                ..base.clone()
            },
            ScenarioError::StepsEmpty,
        ),
        (
            ScenarioSpec {
                steps: vec![
                    ScenarioStep::open(),
                    ScenarioStep::select(OLD),
                    ScenarioStep::select(NEW),
                ]
                .into_iter()
                .chain((0..6).map(|_| ScenarioStep::wait_for(NEW)))
                .collect(),
                ..base.clone()
            },
            ScenarioError::StepsTooMany(9),
        ),
        (
            ScenarioSpec {
                steps: vec![
                    ScenarioStep::select(OLD),
                    ScenarioStep::open(),
                    ScenarioStep::select(NEW),
                ],
                ..base.clone()
            },
            ScenarioError::OpenNotFirst,
        ),
        (
            ScenarioSpec {
                steps: vec![
                    ScenarioStep::open(),
                    ScenarioStep::open(),
                    ScenarioStep::select(OLD),
                ],
                ..base.clone()
            },
            ScenarioError::OpenNotFirst,
        ),
        (
            ScenarioSpec {
                steps: vec![
                    ScenarioStep::open(),
                    ScenarioStep::select("ghost"),
                    ScenarioStep::select(NEW),
                ],
                ..base.clone()
            },
            ScenarioError::StepKeyUnknown("ghost".into()),
        ),
        (
            ScenarioSpec {
                steps: vec![ScenarioStep::open(), ScenarioStep::select(OLD)],
                ..base.clone()
            },
            ScenarioError::IdentityNeedsTwoSelections,
        ),
        (
            ScenarioSpec {
                steps: vec![
                    ScenarioStep::open(),
                    ScenarioStep::select(OLD),
                    ScenarioStep::select(OLD),
                ],
                ..base.clone()
            },
            ScenarioError::IdentityNeedsTwoSelections,
        ),
        (
            ScenarioSpec {
                rule: Rule::Identity {
                    detail: false,
                    body: false,
                    actions: false,
                },
                ..base.clone()
            },
            ScenarioError::IdentityNeedsCheck,
        ),
        (
            ScenarioSpec {
                rule: Rule::Completion,
                steps: vec![ScenarioStep::open(), ScenarioStep::select(OLD)],
                ..base.clone()
            },
            ScenarioError::CompletionNeedsWait,
        ),
        (
            ScenarioSpec {
                rule: Rule::Completion,
                steps: vec![
                    ScenarioStep::open(),
                    ScenarioStep::select(OLD),
                    ScenarioStep::wait_for(NEW),
                ],
                ..base.clone()
            },
            ScenarioError::CompletionNeedsWait,
        ),
        (
            ScenarioSpec {
                budget: Budget {
                    max_schedules: 0,
                    ..Budget::default()
                },
                ..base.clone()
            },
            ScenarioError::BudgetSchedules(0),
        ),
        (
            ScenarioSpec {
                budget: Budget {
                    max_schedules: 9,
                    ..Budget::default()
                },
                ..base.clone()
            },
            ScenarioError::BudgetSchedules(9),
        ),
        (
            ScenarioSpec {
                budget: Budget {
                    repeats: 2,
                    ..Budget::default()
                },
                ..base.clone()
            },
            ScenarioError::BudgetRepeats(2),
        ),
        (
            ScenarioSpec {
                budget: Budget {
                    repeats: 6,
                    ..Budget::default()
                },
                ..base.clone()
            },
            ScenarioError::BudgetRepeats(6),
        ),
        (
            ScenarioSpec {
                budget: Budget {
                    budget_ms: MIN_BUDGET_MS - 1,
                    ..Budget::default()
                },
                ..base.clone()
            },
            ScenarioError::BudgetMs(MIN_BUDGET_MS - 1),
        ),
        (
            ScenarioSpec {
                budget: Budget {
                    budget_ms: MAX_BUDGET_MS + 1,
                    ..Budget::default()
                },
                ..base.clone()
            },
            ScenarioError::BudgetMs(MAX_BUDGET_MS + 1),
        ),
    ];
    for (spec, expected) in cases {
        assert_eq!(spec.validate(), Err(expected), "case: {spec:?}");
    }
}

#[test]
fn selector_looking_display_text_is_harmless_and_stays_allowed() {
    let mut spec = simple_spec();
    spec.title = "A selector-looking title .iss-rows > li is display text".into();
    spec.items[0].title = ".iss-rows > li".into();
    spec.items[1].label = "PR #42: faster rows".into();
    assert_eq!(spec.validate(), Ok(()));
    let json = serde_json::to_value(&spec).unwrap();
    assert_eq!(json["items"][0]["title"], ".iss-rows > li");

    let mut long_selector = simple_spec();
    long_selector.items[0].title = "button[data-x]".into();
    assert_eq!(long_selector.validate(), Ok(()));
}

#[test]
fn budget_bounds_and_defaults_match_the_research_plan() {
    let budget = Budget::default();
    assert_eq!(budget.max_schedules, 8);
    assert_eq!(budget.repeats, 3);
    assert_eq!(budget.budget_ms, 120_000);
    assert_eq!(budget.validate(), Ok(()));
    assert_eq!(
        Budget {
            max_schedules: 1,
            repeats: 5,
            budget_ms: MIN_BUDGET_MS
        }
        .validate(),
        Ok(())
    );

    let parsed: Budget = serde_json::from_str("{}").unwrap();
    assert_eq!(parsed, Budget::default());
    let parsed: Budget =
        serde_json::from_str(r#"{"maxSchedules":4,"repeats":4,"budgetMs":60000}"#).unwrap();
    assert_eq!(
        parsed,
        Budget {
            max_schedules: 4,
            repeats: 4,
            budget_ms: 60_000
        }
    );
    assert!(serde_json::from_str::<Budget>(r#"{"maxSchedules":4,"unknown":1}"#).is_err());
}

#[test]
fn wire_json_mirrors_the_contract_shapes() {
    let spec = reviews_spec();
    let value = serde_json::to_value(&spec).unwrap();
    assert_eq!(value["fixture"], "reviewsSwitchIdentity");
    assert_eq!(value["rule"], "identity");
    assert_eq!(value["cache"], "cold");
    assert_eq!(value["items"][0]["key"], "old");
    assert_eq!(value["items"][0]["label"], "#41");
    assert_eq!(value["steps"][0], serde_json::json!({"kind": "open"}));
    assert_eq!(
        value["steps"][1],
        serde_json::json!({"kind": "select", "item": "old"})
    );
    assert_eq!(
        value["steps"][2],
        serde_json::json!({"kind": "waitFor", "item": "old"})
    );
    assert_eq!(
        value["budget"],
        serde_json::json!({"maxSchedules": 8, "repeats": 3, "budgetMs": 120000})
    );

    // A contract-shaped scenario JSON (without title/budget) deserializes with defaults.
    let contract_shape = r##"{
        "title": "Switching reviews keeps the selected row and its details in sync",
        "fixture": "reviewsSwitchIdentity",
        "items": [
            {"key": "old", "label": "#41", "title": "Cached review details"},
            {"key": "new", "label": "#42", "title": "Faster row selection"}
        ],
        "rule": "identity",
        "steps": [
            {"kind": "open"},
            {"kind": "select", "item": "old"},
            {"kind": "select", "item": "new"}
        ],
        "cache": "cold"
    }"##;
    let parsed: ScenarioSpec = serde_json::from_str(contract_shape).unwrap();
    assert_eq!(parsed, simple_spec());

    // Dotted fixture ids are accepted as aliases; completion serializes as "completion".
    let dotted = contract_shape
        .replace("reviewsSwitchIdentity", "reviews.switch-identity.v1")
        .replace(r#""rule": "identity""#, r#""rule": "completion""#)
        .replace(
            r#"{"kind": "select", "item": "new"}"#,
            r#"{"kind": "select", "item": "new"}, {"kind": "waitFor", "item": "new"}"#,
        );
    let parsed: ScenarioSpec = serde_json::from_str(&dotted).unwrap();
    assert_eq!(parsed.fixture, FixtureKind::ReviewsSwitchIdentity);
    assert_eq!(parsed.rule, Rule::Completion);
    assert_eq!(serde_json::to_value(parsed.rule).unwrap(), "completion");

    // Partial identity checks are a closed pure-engine extension and round-trip.
    let partial: Rule =
        serde_json::from_str(r#"{"kind":"identity","detail":true,"body":false,"actions":true}"#)
            .unwrap();
    assert_eq!(
        partial,
        Rule::Identity {
            detail: true,
            body: false,
            actions: true
        }
    );
    assert_eq!(
        serde_json::from_str::<Rule>(
            r#"{"kind":"identity","detail":true,"body":false,"actions":true,"x":1}"#
        )
        .is_err(),
        true
    );

    // Closed shapes reject unknown fixtures, rules, steps and fields.
    assert!(
        serde_json::from_str::<ScenarioSpec>(
            &contract_shape.replace("reviewsSwitchIdentity", "settings.theme.v1")
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<ScenarioSpec>(
            &contract_shape.replace(r#""rule": "identity""#, r#""rule": "custom""#)
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<ScenarioSpec>(
            &contract_shape.replace(r#""kind": "open""#, r#""kind": "run""#)
        )
        .is_err()
    );
    assert!(
        serde_json::from_str::<ScenarioSpec>(
            &contract_shape.replace(r#""cache": "cold""#, r#""cache": "cold", "extra": true"#)
        )
        .is_err()
    );
    assert!(serde_json::from_str::<ScenarioStep>(r#"{"kind":"select"}"#).is_err());
    assert!(serde_json::from_str::<ScenarioStep>(r#"{"kind":"open","item":"old"}"#).is_err());
}

#[test]
fn canonical_digest_is_deterministic_and_bound_to_scenario_content() {
    let spec = reviews_spec();
    let canonical = String::from_utf8(spec.canonical_bytes()).unwrap();
    assert_eq!(
        canonical,
        r##"{"title":"Switching reviews keeps the selected row and its details in sync","fixture":"reviewsSwitchIdentity","items":[{"key":"old","label":"#41","title":"Cached review details"},{"key":"new","label":"#42","title":"Faster row selection"}],"rule":"identity","steps":[{"kind":"open"},{"kind":"select","item":"old"},{"kind":"waitFor","item":"old"},{"kind":"select","item":"new"}],"cache":"cold"}"##
    );
    let digest = spec.canonical_digest();
    assert_eq!(digest.len(), 64);
    assert!(
        digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert_eq!(digest, reviews_spec().canonical_digest());
    let round_trip: ScenarioSpec =
        serde_json::from_str(&serde_json::to_string(&spec).unwrap()).unwrap();
    assert_eq!(round_trip.canonical_digest(), digest);

    // The budget is an allowance, not scenario identity.
    let mut more_budget = spec.clone();
    more_budget.budget.budget_ms = 60_000;
    assert_eq!(more_budget.canonical_digest(), digest);

    let mut renamed = spec.clone();
    renamed.title = "Another title".into();
    assert_ne!(renamed.canonical_digest(), digest);
    let mut item = spec.clone();
    item.items[0].title = "Another item title".into();
    assert_ne!(item.canonical_digest(), digest);
    let mut rule = spec.clone();
    rule.rule = Rule::Completion;
    assert_ne!(rule.canonical_digest(), digest);
    let mut cache = spec.clone();
    cache.cache = CacheMode::Warm;
    assert_ne!(cache.canonical_digest(), digest);
    let mut step = spec.clone();
    step.steps[3] = ScenarioStep::select(OLD);
    assert_ne!(step.canonical_digest(), digest);
}

#[test]
fn structural_schedule_validation_is_looser_than_rule_validation() {
    let spec = simple_spec();
    let reduced = vec![ScenarioStep::open(), ScenarioStep::select(OLD)];
    assert_eq!(
        spec.validate_steps(&reduced),
        Err(ScenarioError::IdentityNeedsTwoSelections)
    );
    assert_eq!(spec.validate_schedule_steps(&reduced), Ok(()));

    for (steps, expected) in [
        (Vec::new(), ScenarioError::StepsEmpty),
        (vec![ScenarioStep::select(OLD)], ScenarioError::OpenNotFirst),
        (vec![ScenarioStep::open()], ScenarioError::SelectRequired),
        (
            vec![ScenarioStep::open(), ScenarioStep::select("ghost")],
            ScenarioError::StepKeyUnknown("ghost".into()),
        ),
        (
            vec![ScenarioStep::open(), ScenarioStep::wait_for(OLD)],
            ScenarioError::SelectRequired,
        ),
    ] {
        assert_eq!(spec.validate_schedule_steps(&steps), Err(expected));
    }
}

// ---------------------------------------------------------------------------
// explore.rs
// ---------------------------------------------------------------------------

#[test]
fn generation_is_deterministic_unique_and_bounded() {
    let spec = reviews_spec();
    let budget = spec.budget;
    let first = generate_schedules(&spec, &budget);
    let second = generate_schedules(&spec, &budget);
    assert_eq!(first, second);
    assert_eq!(first.len(), 8);
    assert_eq!(
        first.iter().map(|schedule| schedule.id).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5, 6, 7, 8]
    );
    let labels: Vec<&str> = first
        .iter()
        .map(|schedule| schedule.label.as_str())
        .collect();
    assert_eq!(
        labels,
        vec![
            "baseline",
            "reversed replies",
            "slow target reply",
            "warm cache",
            "return to original",
            "return to original, warm cache",
            "rapid switch",
            "reversed replies, warm cache",
        ]
    );
    // Every schedule is unique by steps, replies and cache.
    let unique: HashSet<_> = first
        .iter()
        .map(|schedule| {
            format!(
                "{:?}{:?}{:?}",
                schedule.steps, schedule.replies, schedule.cache
            )
        })
        .collect();
    assert_eq!(unique.len(), first.len());
    // Every schedule remains a well-formed schedule for the scenario.
    for schedule in &first {
        assert_eq!(spec.validate_schedule_steps(&schedule.steps), Ok(()));
        assert_eq!(
            schedule.cache,
            if schedule.label.contains("warm") {
                CacheMode::Warm
            } else {
                CacheMode::Cold
            }
        );
    }

    // Budget bounds: the limit clamps to 8, 0 yields nothing, and a smaller
    // budget is a prefix with the same ids and seeds.
    let clamped = generate_schedules(
        &spec,
        &Budget {
            max_schedules: 20,
            ..budget
        },
    );
    assert_eq!(clamped.len(), 8);
    assert_eq!(clamped, first);
    assert!(
        generate_schedules(
            &spec,
            &Budget {
                max_schedules: 0,
                ..budget
            }
        )
        .is_empty()
    );
    let three = generate_schedules(
        &spec,
        &Budget {
            max_schedules: 3,
            ..budget
        },
    );
    assert_eq!(three.len(), 3);
    assert_eq!(three, first[..3].to_vec());
}

#[test]
fn reverse_order_releases_the_target_early_and_the_earlier_reply_late() {
    let spec = reviews_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    let by_label = |label: &str| {
        schedules
            .iter()
            .find(|schedule| schedule.label == label)
            .unwrap_or_else(|| panic!("missing schedule {label}"))
    };

    let baseline = by_label("baseline");
    assert_eq!(baseline.steps, spec.steps);
    assert_eq!(baseline.reply_order(), vec![OLD.to_owned(), NEW.to_owned()]);
    assert_eq!(
        baseline.replies,
        vec![
            ReplyPlan {
                item: OLD.into(),
                hold_ms: HOLD_QUICK_MS
            },
            ReplyPlan {
                item: NEW.into(),
                hold_ms: HOLD_QUICK_MS * 2
            },
        ]
    );

    let reversed = by_label("reversed replies");
    assert_eq!(reversed.reply_order(), vec![NEW.to_owned(), OLD.to_owned()]);
    assert_eq!(
        reversed.replies[0],
        ReplyPlan {
            item: NEW.into(),
            hold_ms: HOLD_QUICK_MS
        }
    );
    assert_eq!(
        reversed.replies[1],
        ReplyPlan {
            item: OLD.into(),
            hold_ms: HOLD_SLOW_MS
        }
    );
    assert_eq!(reversed.cache, CacheMode::Cold);

    let slow = by_label("slow target reply");
    assert_eq!(slow.reply_order(), vec![OLD.to_owned(), NEW.to_owned()]);
    assert_eq!(
        slow.replies[1],
        ReplyPlan {
            item: NEW.into(),
            hold_ms: HOLD_SLOW_MS
        }
    );

    let warm = by_label("warm cache");
    assert_eq!(warm.cache, CacheMode::Warm);
    assert_eq!(warm.steps, spec.steps);

    let returned = by_label("return to original");
    assert_eq!(returned.target(), Some(OLD));
    assert_eq!(returned.steps.last(), Some(&ScenarioStep::select(OLD)));
    assert_eq!(returned.reply_order(), vec![OLD.to_owned(), NEW.to_owned()]);
    assert_eq!(
        returned.replies[0],
        ReplyPlan {
            item: OLD.into(),
            hold_ms: HOLD_QUICK_MS
        }
    );
    assert_eq!(
        returned.replies[1],
        ReplyPlan {
            item: NEW.into(),
            hold_ms: HOLD_SLOW_MS
        }
    );

    let rapid = by_label("rapid switch");
    assert_eq!(
        rapid.steps,
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::select(NEW),
        ]
    );
    assert_eq!(rapid.reply_order(), vec![NEW.to_owned(), OLD.to_owned()]);

    let reversed_warm = by_label("reversed replies, warm cache");
    assert_eq!(reversed_warm.cache, CacheMode::Warm);
    assert_eq!(
        reversed_warm.reply_order(),
        vec![NEW.to_owned(), OLD.to_owned()]
    );
}

#[test]
fn every_generated_hold_fits_inside_the_replay_budget_with_margin() {
    let spec = reviews_spec();
    for budget_ms in [MIN_BUDGET_MS, 30_000, DEFAULT_BUDGET_MS] {
        let budget = Budget {
            budget_ms,
            ..Budget::default()
        };
        let schedules = generate_schedules(&spec, &budget);
        assert_eq!(schedules.len(), 8);
        for schedule in schedules {
            let max_hold = schedule
                .replies
                .iter()
                .map(|reply| reply.hold_ms)
                .max()
                .unwrap_or(0);
            assert!(
                max_hold <= HOLD_SLOW_MS + 2 * HOLD_QUICK_MS,
                "{} hold too big",
                schedule.label
            );
            assert!(
                budget_ms - max_hold >= 8_000,
                "{} has no budget margin",
                schedule.label
            );
            // Holds ascend in release order, so array order and hold time agree.
            let holds: Vec<u64> = schedule.replies.iter().map(|reply| reply.hold_ms).collect();
            assert!(
                holds.windows(2).all(|pair| pair[0] <= pair[1]),
                "{} holds not ascending",
                schedule.label
            );
        }
    }
    // A tighter minimum budget is rejected instead of silently truncating holds.
    let mut tight = spec.clone();
    tight.budget.budget_ms = 2_000;
    assert_eq!(tight.validate(), Err(ScenarioError::BudgetMs(2_000)));
}

#[test]
fn simple_scenarios_dedupe_variations_that_do_not_change_the_plan() {
    let spec = simple_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    // Rapid switch is already the scenario's shape; the two reverse-cache
    // combinations collapse onto their single-item equivalents only when they
    // are identical, which they are not here: return-to-original still applies.
    let labels: Vec<&str> = schedules
        .iter()
        .map(|schedule| schedule.label.as_str())
        .collect();
    assert_eq!(
        labels,
        vec![
            "baseline",
            "reversed replies",
            "slow target reply",
            "warm cache",
            "return to original",
            "return to original, warm cache",
            "reversed replies, warm cache",
        ]
    );
    assert!(!labels.contains(&"rapid switch"));
    let unique: HashSet<_> = schedules
        .iter()
        .map(|schedule| {
            format!(
                "{:?}{:?}{:?}",
                schedule.steps, schedule.replies, schedule.cache
            )
        })
        .collect();
    assert_eq!(unique.len(), schedules.len());
}

#[test]
fn completion_and_single_selection_scenarios_only_keep_distinct_plans() {
    let spec = completion_switch_spec();
    let schedules = generate_schedules(&spec, &spec.budget);
    let labels: Vec<&str> = schedules
        .iter()
        .map(|schedule| schedule.label.as_str())
        .collect();
    // Rapid switch would drop the only wait and no longer express completion.
    assert_eq!(
        labels,
        vec![
            "baseline",
            "reversed replies",
            "slow target reply",
            "warm cache",
            "return to original",
            "return to original, warm cache",
            "reversed replies, warm cache",
        ]
    );
    for schedule in &schedules {
        assert_eq!(spec.validate_steps(&schedule.steps), Ok(()));
    }

    let single = ScenarioSpec::new(
        "Opening an issue shows its details",
        FixtureKind::IssuesSwitchIdentity,
        items(),
        Rule::Completion,
        vec![
            ScenarioStep::open(),
            ScenarioStep::select(OLD),
            ScenarioStep::wait_for(OLD),
        ],
        CacheMode::Cold,
    );
    let schedules = generate_schedules(&single, &single.budget);
    let labels: Vec<&str> = schedules
        .iter()
        .map(|schedule| schedule.label.as_str())
        .collect();
    assert_eq!(labels, vec!["baseline", "slow target reply", "warm cache"]);
    assert_eq!(schedules[0].reply_order(), vec![OLD.to_owned()]);
    assert_eq!(schedules[0].replies[0].hold_ms, HOLD_QUICK_MS);
    assert_eq!(schedules[1].replies[0].hold_ms, HOLD_SLOW_MS);
    assert_eq!(schedules[2].cache, CacheMode::Warm);
}

#[test]
fn unselected_items_are_not_planned_and_seeds_are_content_bound() {
    let mut spec = reviews_spec();
    spec.items.push(ScenarioItem {
        key: "third".into(),
        label: "#43".into(),
        title: "Another review".into(),
    });
    let schedules = generate_schedules(&spec, &spec.budget);
    for schedule in &schedules {
        assert!(!schedule.reply_order().iter().any(|item| item == "third"));
        assert!(
            schedule
                .reply_order()
                .iter()
                .all(|item| item == OLD || item == NEW)
        );
    }
    let baseline = &schedules[0];
    assert_eq!(baseline.reply_order(), vec![OLD.to_owned(), NEW.to_owned()]);

    // Seeds are deterministic and depend on the scenario; a renamed scenario
    // (different digest) changes them, while a narrower budget keeps the prefix.
    let again = generate_schedules(&spec, &spec.budget);
    assert_eq!(baseline.seed, again[0].seed);
    let mut renamed = spec.clone();
    renamed.title = "Another identity scenario".into();
    let renamed_schedules = generate_schedules(&renamed, &renamed.budget);
    assert_ne!(baseline.seed, renamed_schedules[0].seed);
    let three = generate_schedules(
        &spec,
        &Budget {
            max_schedules: 3,
            ..spec.budget
        },
    );
    assert_eq!(
        three.iter().map(|s| s.seed).collect::<Vec<_>>(),
        schedules[..3].iter().map(|s| s.seed).collect::<Vec<_>>()
    );
}

#[test]
fn three_selection_scenarios_plan_the_poison_reply_correctly() {
    let mut spec = simple_spec();
    spec.items = vec![
        ScenarioItem {
            key: "first".into(),
            label: "#40".into(),
            title: "First".into(),
        },
        items()[0].clone(),
        items()[1].clone(),
    ];
    spec.steps = vec![
        ScenarioStep::open(),
        ScenarioStep::select("first"),
        ScenarioStep::select(OLD),
        ScenarioStep::select(NEW),
    ];
    assert_eq!(spec.validate(), Ok(()));
    let schedules = generate_schedules(&spec, &spec.budget);
    let reversed = schedules
        .iter()
        .find(|s| s.label == "reversed replies")
        .unwrap();
    assert_eq!(
        reversed.reply_order(),
        vec![NEW.to_owned(), OLD.to_owned(), "first".to_owned()]
    );
    assert_eq!(reversed.replies[0].hold_ms, HOLD_QUICK_MS);
    assert_eq!(reversed.replies[1].hold_ms, HOLD_SLOW_MS);
    assert_eq!(reversed.replies[2].hold_ms, HOLD_SLOW_MS + HOLD_QUICK_MS);
    let returned = schedules
        .iter()
        .find(|s| s.label == "return to original")
        .unwrap();
    assert_eq!(returned.target(), Some("first"));
    assert_eq!(returned.reply_order()[0], "first");
}

#[test]
fn invalid_specs_generate_no_schedules() {
    let mut spec = reviews_spec();
    spec.items.truncate(1);
    assert!(generate_schedules(&spec, &Budget::default()).is_empty());
    let mut spec = reviews_spec();
    spec.title = String::new();
    assert!(generate_schedules(&spec, &Budget::default()).is_empty());
    let valid = reviews_spec();
    assert!(
        generate_schedules(
            &valid,
            &Budget {
                max_schedules: 0,
                ..valid.budget
            }
        )
        .is_empty()
    );
    assert_eq!(
        generate_schedules(
            &valid,
            &Budget {
                max_schedules: 1,
                ..valid.budget
            }
        )
        .len(),
        1
    );
}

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
        assert_eq!(result.verdict, Verdict::Fail);
        assert_eq!(result.violation, Some(ViolationKind::NotCompleted));
        assert!(!result.completed);
        assert_eq!(result.earliest.as_ref().unwrap().seq, 1);

        // A completed flag on a page with no visible detail/body does not pass.
        let lying =
            Observation::completed(vec![Sample::new(1, 40, "ready").selected(NEW).completed()]);
        let result = judge(&rule_spec, &schedule, &lying);
        assert_eq!(result.verdict, Verdict::Fail);
        assert_eq!(result.violation, Some(ViolationKind::NotCompleted));
        assert!(!result.completed);

        // Completed content for the wrong item does not complete the target.
        let wrong_item = Observation::completed(vec![ready(1, 40, OLD).completed()]);
        let result = judge(&rule_spec, &schedule, &wrong_item);
        assert_eq!(result.verdict, Verdict::Fail);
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

    // With the body check disabled, a mismatched body passes; the detail check
    // still catches the selected/detail disagreement.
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

// ---------------------------------------------------------------------------
// shrink.rs
// ---------------------------------------------------------------------------

fn stale_app_run(spec: &ScenarioSpec, schedule: &Schedule) -> ScheduleResult {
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
