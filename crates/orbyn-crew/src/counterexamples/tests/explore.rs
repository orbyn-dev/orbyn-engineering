use super::*;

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
