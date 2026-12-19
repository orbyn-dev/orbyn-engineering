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
    // The same revision dispatches once quiet hours end; the skip is not a 7-day dedup receipt.
    assert_eq!(
        core.trigger_routine_chain(&project_id, &check_routine.id, "rev-quiet", 0, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::Dispatched
    );
    assert_eq!(
        core.trigger_routine_chain(&project_id, &check_routine.id, "rev-quiet", 0, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::AlreadyProcessed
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

#[test]
fn observation_feeds_the_briefing_once_and_respects_the_approval_boundary() {
    use orbyn_contracts::{AlwaysOnObservationKind, RecordObservationRequest};
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let register = |name: &str, action_kind, next_routine_id| {
        core.create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: name.into(),
                trigger_kind: RoutineTriggerKind::CiFailure,
                next_routine_id,
                action_kind,
                requires_approval: Some(false),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(true),
            },
            "person",
        )
        .unwrap()
    };
    let final_step = register("Review patch", RoutineActionKind::IndependentReview, None);
    let correction = register(
        "Prepare patch",
        RoutineActionKind::PrepareCorrection,
        Some(final_step.id.clone()),
    );
    register(
        "Verify feature",
        RoutineActionKind::RevalidateFeature,
        Some(correction.id.clone()),
    );
    for revision in ["rev-1", "rev-1", "rev-2"] {
        core.record_always_on_observation(
            &project_id,
            RecordObservationRequest {
                kind: AlwaysOnObservationKind::CiFailure,
                source_key: "pr-1".into(),
                revision: revision.into(),
                dedup_key: "pr-1-check".into(),
                summary: "Check failed".into(),
                owned_paths: vec![],
                evidence_uri: None,
                status: None,
            },
            None,
        )
        .unwrap();
    }
    let briefing = core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(
        briefing
            .unresolved_blockers
            .iter()
            .filter(|item| item.source == "routine")
            .count(),
        2
    );
    let actions = briefing.recommended_next_actions.join(" ");
    assert!(actions.contains("Resolve 2 blocker"));
    assert!(!actions.contains("Review patch"));

    // Approving the paused correction executes its bounded repair, creates a proposal and
    // continues the linked chain without bypassing the next approval boundary.
    let feature = core
        .register_feature_watcher(
            &project_id,
            orbyn_contracts::RegisterFeatureHealthRequest {
                feature_key: "checkout".into(),
                title: "Checkout".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["chk".into()],
                bound_paths: vec!["src/checkout".into()],
                bound_design_frames: vec![],
                verified_revision: None,
                watcher_enabled: Some(true),
                evidence_uri: None,
            },
        )
        .unwrap();
    let approved = core
        .approve_crew_routine_chain(&project_id, &correction.id, "rev-2")
        .unwrap();
    assert_eq!(
        approved.status,
        orbyn_contracts::RoutineReceiptStatus::Completed
    );
    assert_eq!(
        core.store
            .get_crew_feature_health(&project_id, &feature.id)
            .unwrap()
            .repair_attempts_for_rev,
        1
    );
    assert_eq!(
        core.list_feature_repair_proposals(&project_id)
            .unwrap()
            .len(),
        1
    );
    // Independent review has no reviewer worker to launch from a synchronous routine action;
    // the receipt records that honest outcome instead of claiming a review completed.
    assert_eq!(
        core.store
            .get_crew_routine_receipt(&project_id, &final_step.id, "rev-2")
            .unwrap()
            .unwrap()
            .status,
        orbyn_contracts::RoutineReceiptStatus::Failed
    );
}

#[test]
fn routine_actions_are_real_or_record_honest_skips() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let register = |name: &str, action_kind| {
        core.create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: name.into(),
                trigger_kind: RoutineTriggerKind::DesignChange,
                next_routine_id: None,
                action_kind,
                requires_approval: Some(true),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(true),
            },
            "person",
        )
        .unwrap()
    };
    let run = |routine_id: &str, revision: &str| {
        assert_eq!(
            core.trigger_routine_chain(&project_id, routine_id, revision, 0, 14, false)
                .unwrap(),
            RoutineTriggerOutcome::PausedForApproval
        );
        core.approve_crew_routine_chain(&project_id, routine_id, revision)
            .unwrap()
            .status
    };

    let drift = register("Compare drift", RoutineActionKind::CompareDesignDrift);
    assert_eq!(
        run(&drift.id, "rev-drift"),
        orbyn_contracts::RoutineReceiptStatus::Completed
    );
    let revalidate = register("Revalidate", RoutineActionKind::RevalidateFeature);
    assert_eq!(
        run(&revalidate.id, "rev-revalidate"),
        orbyn_contracts::RoutineReceiptStatus::Completed
    );
    let correction = register("Prepare correction", RoutineActionKind::PrepareCorrection);
    assert_eq!(
        run(&correction.id, "rev-correction"),
        orbyn_contracts::RoutineReceiptStatus::Completed
    );

    // These actions need a live page host, reviewer run or prepared branch. None exists in a
    // synchronous routine dispatch, so each records a failed receipt and an audited skip reason.
    for (name, action_kind, revision, reason_part) in [
        (
            "Visual drift check",
            RoutineActionKind::RunVisualCheck,
            "rev-visual",
            "no browser check ran",
        ),
        (
            "Review patch",
            RoutineActionKind::IndependentReview,
            "rev-review",
            "no review ran",
        ),
        (
            "Prepare linked PR",
            RoutineActionKind::PrepareLinkedPr,
            "rev-pr",
            "no linked pull request was created",
        ),
    ] {
        let routine = register(name, action_kind);
        assert_eq!(
            run(&routine.id, revision),
            orbyn_contracts::RoutineReceiptStatus::Failed,
            "{name}"
        );
        let audit = core
            .store
            .list_audit(None, 200)
            .unwrap()
            .into_iter()
            .find(|row| {
                row.action == "crew.routines.action_executed"
                    && row.detail["routineId"] == routine.id
                    && row.detail["sourceRevision"] == revision
            })
            .unwrap_or_else(|| panic!("{name} action audit"));
        assert_eq!(audit.detail["detail"]["outcome"], "skipped", "{name}");
        assert!(
            audit.detail["detail"]["reason"]
                .as_str()
                .is_some_and(|text| text.contains(reason_part)),
            "{name}: {}",
            audit.detail["detail"]["reason"]
        );
    }
}

