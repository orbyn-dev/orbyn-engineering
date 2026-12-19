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
    // Type/serde defaults stay finite for legacy records, omitted modes and unknown-mode
    // fallbacks; only new profiles pin continuous version 1.
    assert_eq!(
        CrewExecutionPolicy::default().mode,
        CrewExecutionMode::Finite
    );
    assert_eq!(CrewExecutionMode::default(), CrewExecutionMode::Finite);
    assert_eq!(
        CrewExecutionPolicy::default(),
        CrewExecutionPolicy {
            version: EXECUTION_POLICY_VERSION,
            mode: CrewExecutionMode::Finite,
        }
    );
    assert_eq!(
        CrewExecutionPolicy::continuous().mode,
        CrewExecutionMode::Continuous
    );
    assert_eq!(
        CrewExecutionPolicy::continuous().version,
        EXECUTION_POLICY_VERSION
    );

    // New/unconfigured profiles pin explicit continuous version 1.
    let unconfigured = ProjectCrewProfile::unconfigured("proj-1");
    assert_eq!(
        unconfigured.execution_policy,
        Some(CrewExecutionPolicy {
            version: EXECUTION_POLICY_VERSION,
            mode: CrewExecutionMode::Continuous,
        })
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

    // Unsupported saved policy: preserved exactly; effective finite fallback; explicit ceiling kept.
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
    assert_eq!(read.effective_policy, CrewExecutionPolicy::default());
    assert!(read.fallback);
    assert_eq!(read.turn_budget, 40);
    assert_eq!(read.chief_wake_ceiling, 30);
    let wire = serde_json::to_value(&read).unwrap();
    assert_eq!(wire["saved_policy"]["version"], 2);
    assert_eq!(wire["saved_policy"]["mode"], "adaptive");
    assert_eq!(wire["effective_policy"]["mode"], "finite");
    assert_eq!(wire["fallback"], true);
}

#[test]
fn stop_and_goal_status_codes_round_trip_as_closed_snake_case() {
    use crate::crew::profile::{CrewGoalStatusRead, CrewStopCode};
    for (code, text) in [
        (CrewStopCode::TurnBudget, "turn_budget"),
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
