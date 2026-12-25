use super::*;

// ---------------------------------------------------------------------------
// fixtures.rs: the closed fixture allowlist and its wire mirror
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
            "inbox.draft-preservation.v1",
            "chief.model-inheritance.v1",
            "reviews.switch-identity-fixture.v1",
        ]
    );
    assert_eq!(
        FixtureKind::InboxDraftPreservation.id(),
        "inbox.draft-preservation.v1"
    );
    assert_eq!(
        FixtureKind::ChiefModelInheritance.name(),
        "chief.model-inheritance"
    );
    for (fixture, wire) in [
        (FixtureKind::ReviewsSwitchIdentity, "reviewsSwitchIdentity"),
        (FixtureKind::IssuesSwitchIdentity, "issuesSwitchIdentity"),
        (
            FixtureKind::InboxDraftPreservation,
            "inboxDraftPreservation",
        ),
        (FixtureKind::ChiefModelInheritance, "chiefModelInheritance"),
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
fn calibration_fixture_contract_shape_and_aliases() {
    // The third closed fixture is the calibration fixture (the hand-authored broken Reviews page);
    // its contract wire value and dotted aliases deserialize to the same FixtureKind.
    let contract_shape = r##"{
        "title": "Switching reviews keeps the selected row and its details in sync",
        "fixture": "reviewsSwitchIdentityFixture",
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
    assert_eq!(parsed.fixture, FixtureKind::ReviewsSwitchIdentityFixture);
    assert_eq!(parsed.validate(), Ok(()));
    assert_eq!(
        serde_json::to_value(&parsed).unwrap()["fixture"],
        "reviewsSwitchIdentityFixture"
    );
    assert_eq!(
        serde_json::to_value(FixtureKind::ReviewsSwitchIdentityFixture).unwrap(),
        "reviewsSwitchIdentityFixture"
    );
    for alias in [
        "reviews.switch-identity-fixture.v1",
        "reviews.switch-identity-fixture",
    ] {
        let parsed: ScenarioSpec =
            serde_json::from_str(&contract_shape.replace("reviewsSwitchIdentityFixture", alias))
                .unwrap();
        assert_eq!(parsed.fixture, FixtureKind::ReviewsSwitchIdentityFixture);
    }
    assert!(
        serde_json::from_str::<ScenarioSpec>(
            &contract_shape.replace("reviewsSwitchIdentityFixture", "settings.theme.v1")
        )
        .is_err()
    );
}
