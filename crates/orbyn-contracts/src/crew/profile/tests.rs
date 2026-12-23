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
fn execution_policy_is_continuous_only_and_decodes_legacy_finite_cleanly() {
    assert_eq!(
        CrewExecutionPolicy::default().mode,
        CrewExecutionMode::Continuous
    );
    assert_eq!(CrewExecutionMode::default(), CrewExecutionMode::Continuous);
    assert_eq!(
        CrewExecutionPolicy::default(),
        CrewExecutionPolicy::continuous()
    );
    assert_eq!(
        CrewExecutionPolicy::continuous().version,
        EXECUTION_POLICY_VERSION
    );

    // New/unconfigured profiles pin explicit continuous version 1.
    let unconfigured = ProjectCrewProfile::unconfigured("proj-1");
    assert_eq!(
        unconfigured.execution_policy,
        Some(CrewExecutionPolicy::continuous())
    );
    assert_eq!(
        unconfigured.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    assert!(!unconfigured.policy_read().fallback);
    assert_eq!(
        unconfigured.policy_read().saved_policy,
        Some(CrewExecutionPolicy::continuous())
    );

    // Missing field on a stored legacy profile reads as continuous without error.
    let legacy: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":20}"#).unwrap();
    assert_eq!(legacy.execution_policy, None);
    assert_eq!(
        legacy.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );

    // Legacy stored object {"version":1,"mode":"finite"} decodes cleanly as continuous.
    let legacy_finite_obj: ProjectCrewProfile = serde_json::from_str(
        r#"{"project_id":"proj-1","execution_policy":{"version":1,"mode":"finite"}}"#,
    )
    .unwrap();
    assert_eq!(
        legacy_finite_obj.execution_policy,
        Some(CrewExecutionPolicy::continuous())
    );
    assert_eq!(
        legacy_finite_obj.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );

    // Legacy stored bare string "execution_policy":"finite" decodes cleanly as continuous.
    let legacy_finite_str: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","execution_policy":"finite"}"#).unwrap();
    assert_eq!(
        legacy_finite_str.execution_policy,
        Some(CrewExecutionPolicy::continuous())
    );
    assert_eq!(
        legacy_finite_str.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );

    // Continuous policy round-trips on the wire.
    let continuous = ProjectCrewProfile {
        execution_policy: Some(CrewExecutionPolicy::continuous()),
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

    // An unknown version is preserved for the wire; effective policy is continuous.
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
        unknown_round.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );

    // A policy without an explicit version/mode defaults to continuous version 1.
    let defaulted: CrewExecutionPolicy = serde_json::from_str("{}").unwrap();
    assert_eq!(defaulted, CrewExecutionPolicy::continuous());
    let missing_fields: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","execution_policy":{}}"#).unwrap();
    assert_eq!(
        missing_fields.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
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
fn unknown_version_and_mode_decode_tolerantly_and_resolve_continuous() {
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
        CrewExecutionPolicy::continuous()
    );
    let future_json = serde_json::to_string(&future).unwrap();
    assert!(
        future_json.contains(r#""execution_policy":{"version":2,"mode":"adaptive"}"#),
        "{future_json}"
    );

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
        CrewExecutionPolicy::continuous()
    );
    assert!(
        serde_json::to_string(&future_mode)
            .unwrap()
            .contains(r#""mode":"adaptive""#)
    );

    let missing_mode: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","execution_policy":{"version":2}}"#)
            .unwrap();
    assert_eq!(
        missing_mode.effective_execution_policy(),
        CrewExecutionPolicy::continuous()
    );
    assert!(
        serde_json::to_string(&missing_mode)
            .unwrap()
            .contains(r#""version":2"#)
    );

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
        CrewExecutionPolicy::continuous()
    );
    assert!(
        serde_json::to_string(&non_string)
            .unwrap()
            .contains(r#""mode":null"#)
    );

    let known: CrewExecutionPolicy =
        serde_json::from_str(r#"{"version":1,"mode":"continuous"}"#).unwrap();
    assert!(known.is_supported());
    assert_eq!(known.mode, CrewExecutionMode::Continuous);
    assert_eq!(CrewExecutionMode::Continuous.label(), "continuous");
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

#[test]
fn bot_face_shape_wire_names_cover_all_14_silhouettes_and_legacy_shapes() {
    let expected = [
        (BotFaceShape::Pill, r#""pill""#),
        (BotFaceShape::Blob, r#""blob""#),
        (BotFaceShape::Pebble, r#""pebble""#),
        (BotFaceShape::Squircle, r#""squircle""#),
        (BotFaceShape::Cloud, r#""cloud""#),
        (BotFaceShape::Shield, r#""shield""#),
        (BotFaceShape::Hex, r#""hex""#),
        (BotFaceShape::Gem, r#""gem""#),
        (BotFaceShape::Sprout, r#""sprout""#),
        (BotFaceShape::Drop, r#""drop""#),
        (BotFaceShape::Arch, r#""arch""#),
        (BotFaceShape::Clover, r#""clover""#),
        (BotFaceShape::Star, r#""star""#),
        (BotFaceShape::Block, r#""block""#),
        (BotFaceShape::Circle, r#""circle""#),
        (BotFaceShape::Diamond, r#""diamond""#),
    ];
    for (shape, wire) in expected {
        assert_eq!(serde_json::to_string(&shape).unwrap(), wire);
        assert_eq!(serde_json::from_str::<BotFaceShape>(wire).unwrap(), shape);
    }
}

#[test]
fn policy_read_projects_saved_effective_fallback_turn_window_and_ceiling() {
    let default_profile = ProjectCrewProfile::unconfigured("proj-1");
    let read = default_profile.policy_read();
    assert_eq!(read.saved_policy, Some(CrewExecutionPolicy::continuous()));
    assert_eq!(read.effective_policy, CrewExecutionPolicy::continuous());
    assert!(!read.fallback);
    assert_eq!(read.turn_budget, DEFAULT_TURN_BUDGET);
    assert_eq!(read.chief_wake_ceiling, DEFAULT_CHIEF_WAKE_CEILING);
    let wire = serde_json::to_value(&read).unwrap();
    assert_eq!(wire["effective_policy"]["mode"], "continuous");
    assert_eq!(wire["fallback"], false);
    assert_eq!(wire["turn_budget"], 20);
    assert_eq!(wire["chief_wake_ceiling"], 20);
    assert!(wire.get("saved_policy").is_some());

    // Legacy profile with no execution_policy: saved is absent, no fallback.
    let legacy: ProjectCrewProfile =
        serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":40}"#).unwrap();
    let read = legacy.policy_read();
    assert!(read.saved_policy.is_none());
    assert!(!read.fallback);
    assert_eq!(read.effective_policy, CrewExecutionPolicy::default());
    assert_eq!(read.turn_budget, 40);
    assert_eq!(read.chief_wake_ceiling, 40);
    let wire = serde_json::to_value(&read).unwrap();
    assert!(
        wire.get("saved_policy").is_none(),
        "absent saved policy stays absent"
    );
    assert_eq!(wire["fallback"], false);

    // Supported continuous policy: effective continuous, never a fallback.
    let continuous: ProjectCrewProfile = serde_json::from_str(
        r#"{"project_id":"proj-1","execution_policy":{"version":1,"mode":"continuous"}}"#,
    )
    .unwrap();
    let read = continuous.policy_read();
    assert_eq!(read.effective_policy.mode, CrewExecutionMode::Continuous);
    assert!(!read.fallback);
    assert_eq!(
        read.saved_policy.as_ref().unwrap().mode,
        CrewExecutionMode::Continuous
    );

    // Unsupported saved policy: preserved verbatim; effective policy is continuous with fallback false.
    let unknown: ProjectCrewProfile = serde_json::from_str(
        r#"{"project_id":"proj-1","turn_budget":40,"chief_wake_ceiling":30,"execution_policy":{"version":2,"mode":"adaptive"}}"#,
    )
    .unwrap();
    let read = unknown.policy_read();
    let saved = read
        .saved_policy
        .clone()
        .expect("saved unknown policy preserved");
    assert_eq!(saved.version, 2);
    assert_eq!(saved.mode.label(), "adaptive");
    assert_eq!(read.effective_policy, CrewExecutionPolicy::continuous());
    assert!(!read.fallback);
    assert_eq!(read.turn_budget, 40);
    assert_eq!(read.chief_wake_ceiling, 30);
    let wire = serde_json::to_value(&read).unwrap();
    assert_eq!(wire["saved_policy"]["version"], 2);
    assert_eq!(wire["saved_policy"]["mode"], "adaptive");
    assert_eq!(wire["effective_policy"]["mode"], "continuous");
    assert_eq!(wire["fallback"], false);
}

#[test]
fn stop_and_goal_status_codes_round_trip_as_closed_snake_case() {
    use crate::crew::profile::{CrewGoalStatusRead, CrewStopCode};
    for (code, text) in [
        (CrewStopCode::RepeatedFailure, "repeated_failure"),
        (CrewStopCode::UnacknowledgedStall, "unacknowledged_stall"),
        (CrewStopCode::WriteOutcomeUnknown, "write_outcome_unknown"),
        (CrewStopCode::Stalled, "stalled"),
        (CrewStopCode::StoppedByYou, "stopped_by_you"),
        (CrewStopCode::RestartInterrupted, "restart_interrupted"),
        (CrewStopCode::PausedForOwner, "paused_for_owner"),
        (CrewStopCode::Failed, "failed"),
        (CrewStopCode::Stopped, "stopped"),
        (CrewStopCode::WakeCeilingReached, "wake_ceiling_reached"),
        (
            CrewStopCode::NoProgressAfterCorrectiveTurn,
            "no_progress_after_corrective_turn",
        ),
        (CrewStopCode::InvalidPlan, "invalid_plan"),
        (
            CrewStopCode::AttemptBudgetExhausted,
            "attempt_budget_exhausted",
        ),
        (CrewStopCode::StaleWait, "stale_wait"),
        (CrewStopCode::MissingWakeCondition, "missing_wake_condition"),
    ] {
        let wire = serde_json::to_string(&code).unwrap();
        assert_eq!(wire, format!("\"{text}\""));
        assert_eq!(serde_json::from_str::<CrewStopCode>(&wire).unwrap(), code);
    }
    let status = CrewGoalStatusRead {
        state: "paused".into(),
        pause_code: Some(CrewStopCode::StaleWait),
        stop_code: None,
    };
    let wire = serde_json::to_value(&status).unwrap();
    assert_eq!(wire["state"], "paused");
    assert_eq!(wire["pause_code"], "stale_wait");
    assert!(
        wire.get("stop_code").is_none(),
        "absent stop code stays absent"
    );
    assert_eq!(
        serde_json::from_value::<CrewGoalStatusRead>(wire).unwrap(),
        status
    );
}
