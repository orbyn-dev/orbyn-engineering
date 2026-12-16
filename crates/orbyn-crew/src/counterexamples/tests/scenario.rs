use super::*;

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
        FixtureKind::ReviewsSwitchIdentityFixture.id(),
        "reviews.switch-identity-fixture.v1"
    );
    assert_eq!(
        FixtureKind::ReviewsSwitchIdentity.name(),
        "reviews.switch-identity"
    );
    assert_eq!(
        FixtureKind::ReviewsSwitchIdentityFixture.name(),
        "reviews.switch-identity-fixture"
    );
    assert_eq!(FixtureKind::IssuesSwitchIdentity.version(), "1");
    assert_eq!(FixtureKind::ReviewsSwitchIdentityFixture.version(), "1");
    // The allowlist is closed and ordered: the calibration fixture is the third entry and each
    // wire value round-trips through serde and parse.
    assert_eq!(
        FixtureKind::ALL.map(FixtureKind::id),
        [
            "reviews.switch-identity.v1",
            "issues.switch-identity.v1",
            "reviews.switch-identity-fixture.v1",
        ]
    );
    for (fixture, wire) in [
        (FixtureKind::ReviewsSwitchIdentity, "reviewsSwitchIdentity"),
        (FixtureKind::IssuesSwitchIdentity, "issuesSwitchIdentity"),
        (
            FixtureKind::ReviewsSwitchIdentityFixture,
            "reviewsSwitchIdentityFixture",
        ),
    ] {
        assert_eq!(serde_json::to_value(fixture).unwrap(), wire);
        assert_eq!(FixtureKind::parse(wire), Some(fixture));
    }
    assert_eq!(
        FixtureKind::parse("reviews.switch-identity.v1"),
        Some(FixtureKind::ReviewsSwitchIdentity)
    );
    assert_eq!(
        FixtureKind::parse("issuesSwitchIdentity"),
        Some(FixtureKind::IssuesSwitchIdentity)
    );
    assert_eq!(
        FixtureKind::parse("reviews.switch-identity-fixture.v1"),
        Some(FixtureKind::ReviewsSwitchIdentityFixture)
    );
    assert_eq!(
        FixtureKind::parse("reviews.switch-identity-fixture"),
        Some(FixtureKind::ReviewsSwitchIdentityFixture)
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

    // The third closed fixture is the calibration fixture (the hand-authored broken Reviews page);
    // its contract wire value and dotted aliases deserialize to the same FixtureKind.
    let calibration =
        contract_shape.replace("reviewsSwitchIdentity", "reviewsSwitchIdentityFixture");
    let parsed: ScenarioSpec = serde_json::from_str(&calibration).unwrap();
    assert_eq!(parsed.fixture, FixtureKind::ReviewsSwitchIdentityFixture);
    assert_eq!(
        serde_json::to_value(FixtureKind::ReviewsSwitchIdentityFixture).unwrap(),
        "reviewsSwitchIdentityFixture"
    );
    for alias in [
        "reviews.switch-identity-fixture.v1",
        "reviews.switch-identity-fixture",
    ] {
        let parsed: ScenarioSpec =
            serde_json::from_str(&contract_shape.replace("reviewsSwitchIdentity", alias)).unwrap();
        assert_eq!(parsed.fixture, FixtureKind::ReviewsSwitchIdentityFixture);
    }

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
