use super::*;

#[test]
fn a_profile_persisted_before_work_mode_reads_as_isolated() {
    let profile: ProjectCrewProfile = serde_json::from_str(r#"{"project_id":"proj-1"}"#).unwrap();
    assert_eq!(profile.work_mode, CrewWorkMode::Isolated);
}

#[test]
fn work_mode_round_trips_on_the_wire() {
    let profile = ProjectCrewProfile {
        work_mode: CrewWorkMode::Parallel,
        ..ProjectCrewProfile::unconfigured("proj-1")
    };
    let json = serde_json::to_string(&profile).unwrap();
    assert!(json.contains(r#""work_mode":"parallel""#), "{json}");
    let parsed: ProjectCrewProfile = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.work_mode, CrewWorkMode::Parallel);
    assert_eq!(parsed, profile);
}

#[test]
fn chief_wake_ceiling_is_independent_and_legacy_profiles_resolve_from_the_old_effective_cap() {
    let unconfigured = ProjectCrewProfile::unconfigured("proj-1");
    assert_eq!(
        unconfigured.chief_wake_ceiling,
        Some(DEFAULT_CHIEF_WAKE_CEILING)
    );
    assert_eq!(unconfigured.effective_chief_wake_ceiling(), 20);
    assert_eq!(DEFAULT_CHIEF_WAKE_CEILING, 20);

    let legacy: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":40}"#).unwrap();
    assert_eq!(legacy.chief_wake_ceiling, None);
    assert_eq!(legacy.effective_chief_wake_ceiling(), 40);

    let legacy_zero: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":0}"#).unwrap();
    assert_eq!(
        legacy_zero.effective_chief_wake_ceiling(),
        DEFAULT_CHIEF_WAKE_CEILING
    );

    let legacy_absent: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1"}"#).unwrap();
    assert_eq!(legacy_absent.turn_budget, DEFAULT_TURN_BUDGET);
    assert_eq!(
        legacy_absent.effective_chief_wake_ceiling(),
        DEFAULT_CHIEF_WAKE_CEILING
    );

    let explicit: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":40,"chief_wake_ceiling":30}"#)
            .unwrap();
    assert_eq!(explicit.chief_wake_ceiling, Some(30));
    assert_eq!(explicit.effective_chief_wake_ceiling(), 30);

    let explicit_zero: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":40,"chief_wake_ceiling":0}"#)
            .unwrap();
    assert_eq!(explicit_zero.effective_chief_wake_ceiling(), 40);

    let legacy_wire = serde_json::to_string(&ProjectCrewProfile {
        chief_wake_ceiling: None,
        ..ProjectCrewProfile::unconfigured("proj-1")
    })
    .unwrap();
    assert!(!legacy_wire.contains("chief_wake_ceiling"), "{legacy_wire}");
}

#[test]
fn execution_policy_is_versioned_and_legacy_or_unknown_records_read_as_finite() {
    // New/unconfigured profiles pin explicit finite version 1.
    let unconfigured = ProjectCrewProfile::unconfigured("proj-1");
    assert_eq!(
        unconfigured.execution_policy,
        Some(CrewExecutionPolicy {
            version: EXECUTION_POLICY_VERSION,
            mode: CrewExecutionMode::Finite,
        })
    );
    assert_eq!(
        unconfigured.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );

    // Missing field on a stored legacy profile reads as finite; an ambiguous saved 20
    // turn window is still finite.
    let legacy: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":20}"#).unwrap();
    assert_eq!(legacy.execution_policy, None);
    assert_eq!(
        legacy.effective_execution_policy(),
        CrewExecutionPolicy {
            version: EXECUTION_POLICY_VERSION,
            mode: CrewExecutionMode::Finite,
        }
    );

    // Explicit finite and continuous policies round-trip on the wire.
    let finite = ProjectCrewProfile {
        execution_policy: Some(CrewExecutionPolicy::default()),
        ..ProjectCrewProfile::unconfigured("proj-1")
    };
    let finite_json = serde_json::to_string(&finite).unwrap();
    assert!(
        finite_json.contains(r#""execution_policy":{"version":1,"mode":"finite"}"#),
        "{finite_json}"
    );
    let finite_round: ProjectCrewProfile = serde_json::from_str(&finite_json).unwrap();
    assert_eq!(finite_round, finite);

    let continuous = ProjectCrewProfile {
        execution_policy: Some(CrewExecutionPolicy {
            version: EXECUTION_POLICY_VERSION,
            mode: CrewExecutionMode::Continuous,
        }),
        ..ProjectCrewProfile::unconfigured("proj-1")
    };
    let continuous_json = serde_json::to_string(&continuous).unwrap();
    assert!(
        continuous_json.contains(r#""execution_policy":{"version":1,"mode":"continuous"}"#),
        "{continuous_json}"
    );
    let continuous_round: ProjectCrewProfile = serde_json::from_str(&continuous_json).unwrap();
    assert_eq!(continuous_round, continuous);
    assert_eq!(
        continuous_round.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );

    // An unknown version is preserved for the wire but never runs as continuous.
    let unknown = ProjectCrewProfile {
        execution_policy: Some(CrewExecutionPolicy {
            version: EXECUTION_POLICY_VERSION + 1,
            mode: CrewExecutionMode::Continuous,
        }),
        ..ProjectCrewProfile::unconfigured("proj-1")
    };
    let unknown_round: ProjectCrewProfile =
        serde_json::from_str(&serde_json::to_string(&unknown).unwrap()).unwrap();
    assert_eq!(unknown_round.execution_policy, unknown.execution_policy);
    assert_eq!(
        unknown_round.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );
    assert_eq!(
        unknown_round.effective_execution_policy().version,
        EXECUTION_POLICY_VERSION
    );

    // A policy without an explicit version/mode defaults to finite version 1.
    let defaulted: CrewExecutionPolicy = serde_json::from_str("{}").unwrap();
    assert_eq!(defaulted, CrewExecutionPolicy::default());
    let missing_fields: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","execution_policy":{}}"#).unwrap();
    assert_eq!(
        missing_fields.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    let unversioned: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","execution_policy":{"mode":"continuous"}}"#)
            .unwrap();
    assert_eq!(
        unversioned
            .execution_policy
            .as_ref()
            .map(|policy| policy.version),
        Some(EXECUTION_POLICY_VERSION)
    );
    assert_eq!(
        unversioned.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
}

#[test]
fn unknown_version_and_mode_decode_tolerantly_and_fail_safe_to_finite() {
    // Unknown version with an unknown/future mode must not fail decode, must preserve the
    // stored value, and must never run continuous.
    let future: ProjectCrewProfile = serde_json::from_str(
        r#"{"project_id":"proj-1","turn_budget":20,"execution_policy":{"version":2,"mode":"adaptive"}}"#,
    )
    .unwrap();
    let policy = future
        .execution_policy
        .clone()
        .expect("stored policy is kept");
    assert_eq!(policy.version, 2);
    assert!(
        matches!(&policy.mode, CrewExecutionMode::Unrecognized(value) if value.as_str() == Some("adaptive"))
    );
    assert!(!policy.is_supported());
    assert_eq!(
        future.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    let future_json = serde_json::to_string(&future).unwrap();
    assert!(
        future_json.contains(r#""execution_policy":{"version":2,"mode":"adaptive"}"#),
        "{future_json}"
    );

    // A known version with a mode this build does not know is also preserved and finite.
    let future_mode: ProjectCrewProfile = serde_json::from_str(
        r#"{"project_id":"proj-1","execution_policy":{"version":1,"mode":"adaptive"}}"#,
    )
    .unwrap();
    assert!(matches!(
        future_mode
            .execution_policy
            .as_ref()
            .map(|policy| &policy.mode),
        Some(CrewExecutionMode::Unrecognized(value)) if value.as_str() == Some("adaptive")
    ));
    assert_eq!(
        future_mode.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    assert!(
        serde_json::to_string(&future_mode)
            .unwrap()
            .contains(r#""mode":"adaptive""#)
    );

    // A missing mode defaults to finite; an unknown version stays preserved and fail-safe.
    let missing_mode: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","execution_policy":{"version":2}}"#)
            .unwrap();
    assert_eq!(
        missing_mode.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    assert!(
        serde_json::to_string(&missing_mode)
            .unwrap()
            .contains(r#""version":2"#)
    );

    // A non-string mode is tolerated as an unrecognized value and round-trips unchanged.
    let non_string: ProjectCrewProfile = serde_json::from_str(
        r#"{"project_id":"proj-1","execution_policy":{"version":2,"mode":null}}"#,
    )
    .unwrap();
    assert!(matches!(
        non_string
            .execution_policy
            .as_ref()
            .map(|policy| &policy.mode),
        Some(CrewExecutionMode::Unrecognized(serde_json::Value::Null))
    ));
    assert_eq!(
        non_string.effective_execution_policy(),
        CrewExecutionPolicy::default()
    );
    assert!(
        serde_json::to_string(&non_string)
            .unwrap()
            .contains(r#""mode":null"#)
    );

    // Known version 1 policies remain supported and run as stored.
    let known: CrewExecutionPolicy =
        serde_json::from_str(r#"{"version":1,"mode":"continuous"}"#).unwrap();
    assert!(known.is_supported());
    assert_eq!(known.mode, CrewExecutionMode::Continuous);
    assert_eq!(CrewExecutionMode::default(), CrewExecutionMode::Finite);
    assert_eq!(CrewExecutionMode::Finite.label(), "finite");
    assert_eq!(
        CrewExecutionMode::Unrecognized(serde_json::json!(7)).label(),
        "7"
    );
}

#[test]
fn bot_face_style_wire_names_and_legacy_defaults() {
    let expected = [
        (BotFaceStyle::Mochi, r#""mochi""#),
        (BotFaceStyle::BabyBoss, r#""baby_boss""#),
        (BotFaceStyle::PeekABoo, r#""peek_a_boo""#),
        (BotFaceStyle::CapBaby, r#""cap_baby""#),
        (BotFaceStyle::CoffeeHoodie, r#""coffee_hoodie""#),
        (BotFaceStyle::Doodle, r#""doodle""#),
        (BotFaceStyle::Pixel, r#""pixel""#),
        (BotFaceStyle::Ahoge, r#""ahoge""#),
    ];
    for (style, wire) in expected {
        assert_eq!(serde_json::to_string(&style).unwrap(), wire);
        assert_eq!(serde_json::from_str::<BotFaceStyle>(wire).unwrap(), style);
    }

    let legacy_bot: CrewBotConfig =
        serde_json::from_str(r#"{"id":"builder","name":"Builder","provider":"codex"}"#).unwrap();
    assert_eq!(legacy_bot.face_style, BotFaceStyle::Mochi);

    let legacy_settings: CrewGlobalSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(legacy_settings.default_face_style, BotFaceStyle::Mochi);
}
