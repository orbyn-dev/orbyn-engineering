//! Story tests for Connected Conditional Routines (Phase 6).

use orbyn_contracts::{
    CreateRoutineChainRequest, RoutineActionKind, RoutineTriggerKind, RoutineTriggerOutcome,
};

use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::crew::routines::{MAX_CHAIN_HOPS, dag};
use crate::error::CoreError;

fn open_core() -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    (Core::open(cfg).unwrap(), dir)
}

fn trusted_project(core: &Core, dir: &crate::testing::TempDir) -> String {
    let project = fixtures::project(core, &dir.path().to_string_lossy(), "RoutinesProj", false);
    core.store.trust_project(&project.id, "test").unwrap();
    project.id
}

#[test]
fn static_cycle_detection_rejects_self_and_indirect_cycles() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);

    let a = core
        .create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: "Step A".into(),
                trigger_kind: RoutineTriggerKind::DesignChange,
                next_routine_id: None,
                action_kind: RoutineActionKind::CompareDesignDrift,
                requires_approval: Some(false),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(true),
            },
            "person",
        )
        .unwrap();

    let b = core
        .create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: "Step B".into(),
                trigger_kind: RoutineTriggerKind::DesignChange,
                next_routine_id: Some(a.id.clone()),
                action_kind: RoutineActionKind::RunVisualCheck,
                requires_approval: Some(false),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(true),
            },
            "person",
        )
        .unwrap();

    // Direct self-loop A -> A refused.
    assert!(matches!(
        core.link_crew_routine_chain(&project_id, &a.id, Some(&a.id), "person"),
        Err(CoreError::Invalid(_))
    ));

    // Indirect cycle A -> B -> A refused.
    assert!(matches!(
        core.link_crew_routine_chain(&project_id, &a.id, Some(&b.id), "person"),
        Err(CoreError::Invalid(_))
    ));

    // Pure DAG check also confirms A -> B -> A is a loop.
    let chains = core.list_crew_routine_chains(&project_id).unwrap();
    assert!(dag::makes_loop(&chains, &a.id, Some(&b.id)));
    assert!(dag::makes_loop(&chains, &a.id, Some(&a.id)));
    assert!(!dag::makes_loop(&chains, "new-node", Some(&b.id)));
}

#[test]
fn hop_limit_dedup_quiet_hours_and_approval_gate_enforced() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);

    // Read-only routine with quiet hours 22:00..06:00 UTC and no approval required.
    let check_routine = core
        .create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: "Visual drift check".into(),
                trigger_kind: RoutineTriggerKind::DesignChange,
                next_routine_id: None,
                action_kind: RoutineActionKind::RunVisualCheck,
                requires_approval: Some(false),
                quiet_hours_start: Some(22),
                quiet_hours_end: Some(6),
                enabled: Some(true),
            },
            "person",
        )
        .unwrap();

    // Hop limit: MAX_CHAIN_HOPS = 4 is rejected.
    assert_eq!(
        core.trigger_routine_chain(
            &project_id,
            &check_routine.id,
            "rev-hop",
            MAX_CHAIN_HOPS,
            12,
            false
        )
        .unwrap(),
        RoutineTriggerOutcome::HopLimitExceeded
    );

    // Quiet hours (23:00 UTC is inside 22..06) -> SkippedQuietHours.
    assert_eq!(
        core.trigger_routine_chain(&project_id, &check_routine.id, "rev-quiet", 0, 23, false)
            .unwrap(),
        RoutineTriggerOutcome::SkippedQuietHours
    );

    // Normal daytime hour (14:00 UTC) -> Dispatched.
    assert_eq!(
        core.trigger_routine_chain(&project_id, &check_routine.id, "rev-1", 0, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::Dispatched
    );

    // Replaying the exact same (routine_id, source_revision) produces 0 new work!
    assert_eq!(
        core.trigger_routine_chain(&project_id, &check_routine.id, "rev-1", 0, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::AlreadyProcessed
    );

    // Mutating routine (PrepareCorrection) ALWAYS requires approval even if omitted/false.
    let mutating = core
        .create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: "Prepare correction".into(),
                trigger_kind: RoutineTriggerKind::CiFailure,
                next_routine_id: None,
                action_kind: RoutineActionKind::PrepareCorrection,
                requires_approval: Some(false),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(true),
            },
            "person",
        )
        .unwrap();
    assert!(mutating.requires_approval);

    // Without approval -> pauses before mutating step.
    assert_eq!(
        core.trigger_routine_chain(&project_id, &mutating.id, "rev-fix", 1, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::PausedForApproval
    );

    // Replaying without approval -> AlreadyProcessed (0 duplicate work).
    assert_eq!(
        core.trigger_routine_chain(&project_id, &mutating.id, "rev-fix", 1, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::AlreadyProcessed
    );

    // Explicit human approval dispatches the paused step.
    assert_eq!(
        core.trigger_routine_chain(&project_id, &mutating.id, "rev-fix", 1, 14, true)
            .unwrap(),
        RoutineTriggerOutcome::Dispatched
    );

    // Replaying after dispatch -> AlreadyProcessed.
    assert_eq!(
        core.trigger_routine_chain(&project_id, &mutating.id, "rev-fix", 1, 14, true)
            .unwrap(),
        RoutineTriggerOutcome::AlreadyProcessed
    );

    // Explicitly approving a PausedForApproval receipt during quiet hours dispatches
    // cleanly instead of overwriting PausedForApproval with SkippedQuietHours.
    let quiet_mutating = core
        .create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: "Quiet-hours linked PR".into(),
                trigger_kind: RoutineTriggerKind::CiFailure,
                next_routine_id: None,
                action_kind: RoutineActionKind::PrepareLinkedPr,
                requires_approval: Some(true),
                quiet_hours_start: Some(22),
                quiet_hours_end: Some(6),
                enabled: Some(true),
            },
            "person",
        )
        .unwrap();
    assert_eq!(
        core.trigger_routine_chain(&project_id, &quiet_mutating.id, "rev-q1", 0, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::PausedForApproval
    );
    assert_eq!(
        core.trigger_routine_chain(&project_id, &quiet_mutating.id, "rev-q1", 0, 23, true)
            .unwrap(),
        RoutineTriggerOutcome::Dispatched
    );
}
