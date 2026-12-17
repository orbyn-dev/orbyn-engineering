//! Frozen wire behaviour of the Return Briefing before its read model was extracted.
//! The expected value in `expected` is built from the seeded domain records and the documented
//! bucket rules; it never calls the briefing implementation.

use orbyn_contracts::{
    AlwaysOnObservationKind, AttachDecisionEvidenceRequest, CheckpointStatus,
    CreateRoutineChainRequest, CrewReturnBriefing, DecisionEvidenceCheckKind,
    DecisionEvidenceResult, FeatureHealthState, RecordDecisionRequest, RecordObservationRequest,
    RegisterFeatureHealthRequest, ReplaySafetyClass, RoutineActionKind, RoutineTriggerKind,
    RoutineTriggerOutcome, SaveCheckpointRequest,
};

use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::CoreError;

mod expected;

use expected::expected_briefing;

fn open_core() -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    (Core::open(cfg).unwrap(), dir)
}

struct Seeded {
    project_id: String,
    other_project_id: String,
    untrusted_project_id: String,
}

fn seed(core: &Core, dir: &crate::testing::TempDir) -> Seeded {
    let p1_dir = dir.path().join("project-one");
    let p2_dir = dir.path().join("project-two");
    let p3_dir = dir.path().join("project-untrusted");
    for path in [&p1_dir, &p2_dir, &p3_dir] {
        std::fs::create_dir_all(path).unwrap();
    }
    let project = fixtures::project(core, &p1_dir.to_string_lossy(), "BriefingFrozen", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let other = fixtures::project(core, &p2_dir.to_string_lossy(), "BriefingOther", false);
    core.store.trust_project(&other.id, "test").unwrap();
    let untrusted = fixtures::project(core, &p3_dir.to_string_lossy(), "BriefingUntrusted", false);

    // 1. Decisions: one contradicted, one revalidated, one active (not shown).
    let decision = core
        .crew_record_decision(
            &project.id,
            RecordDecisionRequest {
                domain: "auth".into(),
                setting_key: Some("session_ttl".into()),
                title: "Keep JWT TTL at 15m".into(),
                rule_summary: "Access tokens must expire within 15 minutes.".into(),
                choice_kind: "policy".into(),
                rationale: Some("Limits blast radius.".into()),
                assumptions: None,
                invalidation_conditions: None,
                source_kind: None,
                source_ref_id: None,
                origin_revision: Some("rev-1".into()),
                scopes: None,
            },
        )
        .unwrap();
    core.crew_attach_decision_evidence(
        &project.id,
        &decision.id,
        AttachDecisionEvidenceRequest {
            version_id: decision.current_version_id.clone(),
            check_id: "check-auth".into(),
            check_kind: DecisionEvidenceCheckKind::ProjectTest,
            tested_revision: "rev-2".into(),
            config_digest: "cfg-1".into(),
            result: DecisionEvidenceResult::Fail,
            evidence_uri: Some("log://auth-fail".into()),
        },
    )
    .unwrap();
    let verified = core
        .crew_record_decision(
            &project.id,
            RecordDecisionRequest {
                domain: "cache".into(),
                setting_key: Some("ttl".into()),
                title: "Cache TTL at 60s".into(),
                rule_summary: "Cache entries expire after 60 seconds.".into(),
                choice_kind: "policy".into(),
                rationale: None,
                assumptions: None,
                invalidation_conditions: None,
                source_kind: None,
                source_ref_id: None,
                origin_revision: Some("rev-1".into()),
                scopes: None,
            },
        )
        .unwrap();
    core.crew_attach_decision_evidence(
        &project.id,
        &verified.id,
        AttachDecisionEvidenceRequest {
            version_id: verified.current_version_id.clone(),
            check_id: "check-cache".into(),
            check_kind: DecisionEvidenceCheckKind::ProjectTest,
            tested_revision: "rev-2".into(),
            config_digest: "cfg-1".into(),
            result: DecisionEvidenceResult::Unknown,
            evidence_uri: None,
        },
    )
    .unwrap();
    let passed = core
        .record_verification_decision_evidence(
            &project.id,
            std::slice::from_ref(verified.current_version_id.as_ref().unwrap()),
            "crew_verify",
            DecisionEvidenceCheckKind::ProjectTest,
            "rev-3",
            true,
            Some("crew://task/t1/gate/g1"),
        )
        .unwrap();
    assert_eq!(passed, 1);
    core.crew_record_decision(
        &project.id,
        RecordDecisionRequest {
            domain: "routing".into(),
            setting_key: None,
            title: "Route builder tasks to Claude".into(),
            rule_summary: "Builder tasks prefer Claude when available.".into(),
            choice_kind: "preference".into(),
            rationale: None,
            assumptions: None,
            invalidation_conditions: None,
            source_kind: None,
            source_ref_id: None,
            origin_revision: Some("rev-1".into()),
            scopes: None,
        },
    )
    .unwrap();

    // 2. Continuity checkpoints: two paused (one with a reason, one without) and one completed.
    core.crew_save_worker_checkpoint(
        &project.id,
        SaveCheckpointRequest {
            run_id: "run-42".into(),
            bot_id: "bot-backend".into(),
            thread_id: None,
            objective: "Migrate billing webhook".into(),
            completed_steps: vec!["parsed payload".into()],
            changed_files: vec!["src/billing.rs".into()],
            assumptions: vec![],
            remaining_tasks: vec!["verify idempotency".into()],
            verified_evidence: vec![],
            checkpoint_ref: None,
            replay_safety: ReplaySafetyClass::AfterAccept,
            interruption_reason: Some("rate limit after external call".into()),
            status: Some(CheckpointStatus::PausedForOwner),
        },
    )
    .unwrap();
    core.crew_save_worker_checkpoint(
        &project.id,
        SaveCheckpointRequest {
            run_id: "run-43".into(),
            bot_id: "bot-backend".into(),
            thread_id: None,
            objective: "Verify idempotency".into(),
            completed_steps: vec![],
            changed_files: vec![],
            assumptions: vec![],
            remaining_tasks: vec![],
            verified_evidence: vec![],
            checkpoint_ref: None,
            replay_safety: ReplaySafetyClass::AfterAccept,
            interruption_reason: None,
            status: Some(CheckpointStatus::PausedForOwner),
        },
    )
    .unwrap();
    core.crew_save_worker_checkpoint(
        &project.id,
        SaveCheckpointRequest {
            run_id: "run-44".into(),
            bot_id: "bot-backend".into(),
            thread_id: None,
            objective: "Ship invoice export".into(),
            completed_steps: vec!["wrote exporter".into(), "ran fixture".into()],
            changed_files: vec![],
            assumptions: vec![],
            remaining_tasks: vec![],
            verified_evidence: vec![],
            checkpoint_ref: None,
            replay_safety: ReplaySafetyClass::AfterAccept,
            interruption_reason: None,
            status: Some(CheckpointStatus::Completed),
        },
    )
    .unwrap();

    // 3. Observations: open regression, open blocker, and one resolved.
    core.record_always_on_observation(
        &project.id,
        RecordObservationRequest {
            kind: AlwaysOnObservationKind::CiFailure,
            source_key: "github:ci".into(),
            revision: "rev-2".into(),
            dedup_key: "ci:main:unit".into(),
            summary: "Unit suite failed on auth_refresh".into(),
            owned_paths: vec!["src/auth/refresh.rs".into()],
            evidence_uri: Some("ci://run/99".into()),
            status: None,
        },
        None,
    )
    .unwrap();
    core.record_always_on_observation(
        &project.id,
        RecordObservationRequest {
            kind: AlwaysOnObservationKind::DependencyCompat,
            source_key: "dependabot".into(),
            revision: "rev-2".into(),
            dedup_key: "dep:openssl".into(),
            summary: "OpenSSL minor bump pending".into(),
            owned_paths: vec![],
            evidence_uri: None,
            status: None,
        },
        None,
    )
    .unwrap();
    core.record_always_on_observation(
        &project.id,
        RecordObservationRequest {
            kind: AlwaysOnObservationKind::FlakyTest,
            source_key: "test:nightly".into(),
            revision: "rev-1".into(),
            dedup_key: "flaky:login".into(),
            summary: "Login test flaked once".into(),
            owned_paths: vec![],
            evidence_uri: None,
            status: None,
        },
        None,
    )
    .unwrap();
    let resolved = core
        .resolve_always_on_observation(&project.id, "flaky:login", None)
        .unwrap()
        .unwrap();
    assert!(resolved.resolved_at.is_some());

    // 4. Feature health: verified, at-risk, invalidated, restored.
    core.register_feature_health(
        &project.id,
        RegisterFeatureHealthRequest {
            feature_key: "checkout-flow".into(),
            title: "Checkout Flow".into(),
            bound_decision_ids: vec![],
            bound_check_ids: vec!["e2e-checkout".into()],
            bound_paths: vec!["src/checkout".into()],
            bound_design_frames: vec![],
            verified_revision: Some("rev-2".into()),
            watcher_enabled: Some(true),
            evidence_uri: Some("artifact://checkout-pass".into()),
        },
    )
    .unwrap();
    core.register_feature_health(
        &project.id,
        RegisterFeatureHealthRequest {
            feature_key: "billing".into(),
            title: "Billing".into(),
            bound_decision_ids: vec![],
            bound_check_ids: vec![],
            bound_paths: vec!["src/billing".into()],
            bound_design_frames: vec![],
            verified_revision: None,
            watcher_enabled: Some(true),
            evidence_uri: None,
        },
    )
    .unwrap();
    let auth = core
        .register_feature_health(
            &project.id,
            RegisterFeatureHealthRequest {
                feature_key: "auth-login".into(),
                title: "Auth Login".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["e2e-auth".into()],
                bound_paths: vec!["src/auth".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://auth-v1".into()),
            },
        )
        .unwrap();
    let invalidated = core
        .record_feature_revalidation(
            &project.id,
            &auth.id,
            "rev-2",
            false,
            Some("artifact://auth-fail"),
        )
        .unwrap();
    assert_eq!(invalidated.health_state, FeatureHealthState::Invalidated);
    let restored = core
        .register_feature_health(
            &project.id,
            RegisterFeatureHealthRequest {
                feature_key: "search-index".into(),
                title: "Search Index".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec![],
                bound_paths: vec!["src/search".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://search-v1".into()),
            },
        )
        .unwrap();
    core.record_feature_revalidation(
        &project.id,
        &restored.id,
        "rev-2",
        false,
        Some("artifact://search-fail"),
    )
    .unwrap();
    let restored = core
        .record_feature_revalidation(
            &project.id,
            &restored.id,
            "rev-3",
            true,
            Some("artifact://search-pass"),
        )
        .unwrap();
    assert_eq!(restored.health_state, FeatureHealthState::Restored);

    // 5. Routine chains: one paused for approval, one dispatched, one disabled.
    let paused_routine = core
        .create_crew_routine_chain(
            &project.id,
            CreateRoutineChainRequest {
                name: "Prepare auth fix PR".into(),
                trigger_kind: RoutineTriggerKind::CiFailure,
                next_routine_id: None,
                action_kind: RoutineActionKind::PrepareLinkedPr,
                requires_approval: Some(true),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(true),
            },
            "person",
        )
        .unwrap();
    assert_eq!(
        core.trigger_routine_chain(&project.id, &paused_routine.id, "rev-2", 0, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::PausedForApproval
    );
    let dispatched_routine = core
        .create_crew_routine_chain(
            &project.id,
            CreateRoutineChainRequest {
                name: "Run checkout gates".into(),
                trigger_kind: RoutineTriggerKind::CiFailure,
                next_routine_id: None,
                action_kind: RoutineActionKind::RunVisualCheck,
                requires_approval: Some(false),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(true),
            },
            "person",
        )
        .unwrap();
    assert_eq!(
        core.trigger_routine_chain(&project.id, &dispatched_routine.id, "rev-2", 0, 14, false)
            .unwrap(),
        RoutineTriggerOutcome::Dispatched
    );
    let disabled_routine = core
        .create_crew_routine_chain(
            &project.id,
            CreateRoutineChainRequest {
                name: "Paused maintenance".into(),
                trigger_kind: RoutineTriggerKind::CiFailure,
                next_routine_id: None,
                action_kind: RoutineActionKind::CompareDesignDrift,
                requires_approval: Some(false),
                quiet_hours_start: None,
                quiet_hours_end: None,
                enabled: Some(false),
            },
            "person",
        )
        .unwrap();

    // 6. A second trusted project with its own record; the first briefing must not include it.
    core.record_always_on_observation(
        &other.id,
        RecordObservationRequest {
            kind: AlwaysOnObservationKind::StalePr,
            source_key: "github:pulls".into(),
            revision: "other-rev".into(),
            dedup_key: "other:stale".into(),
            summary: "Other project's stale pull request".into(),
            owned_paths: vec![],
            evidence_uri: None,
            status: None,
        },
        None,
    )
    .unwrap();

    let _ = disabled_routine;
    Seeded {
        project_id: project.id,
        other_project_id: other.id,
        untrusted_project_id: untrusted.id,
    }
}

fn is_rfc3339(value: &str) -> bool {
    value.len() >= 20
        && value.ends_with('Z')
        && value.as_bytes().get(4) == Some(&b'-')
        && value.as_bytes().get(7) == Some(&b'-')
        && value.as_bytes().get(10) == Some(&b'T')
        && value.as_bytes().get(13) == Some(&b':')
        && value.as_bytes().get(16) == Some(&b':')
}

#[test]
fn return_briefing_matches_the_frozen_expected_wire_value() {
    let (core, dir) = open_core();
    let seeded = seed(&core, &dir);

    // The compiled default routes this read through the registered Kernel query, so the frozen
    // pre-extraction expectation is checked against the shipped default path.
    let actual = core.crew_return_briefing(&seeded.project_id).unwrap();
    assert!(
        is_rfc3339(&actual.generated_at),
        "generatedAt: {}",
        actual.generated_at
    );
    let mut expected: CrewReturnBriefing = expected_briefing(&core, &seeded.project_id);
    expected.generated_at.clone_from(&actual.generated_at);
    assert_eq!(actual, expected);

    // Spot the independent outcomes so a fixture that silently drops a source fails loudly.
    assert_eq!(actual.decisions_needing_attention.len(), 1);
    assert_eq!(actual.decisions_needing_attention[0].severity, "critical");
    assert_eq!(
        actual
            .verified_outcomes
            .iter()
            .filter(|i| i.source == "decision")
            .count(),
        1
    );
    assert_eq!(
        actual
            .verified_outcomes
            .iter()
            .filter(|i| i.source == "checkpoint")
            .count(),
        1
    );
    assert_eq!(
        actual
            .verified_outcomes
            .iter()
            .filter(|i| i.source == "observation")
            .count(),
        1
    );
    assert_eq!(
        actual
            .verified_outcomes
            .iter()
            .filter(|i| i.source == "feature_health")
            .count(),
        2
    );
    assert_eq!(actual.paused_checkpoints.len(), 2);
    assert_eq!(actual.unresolved_blockers.len(), 2);
    assert_eq!(actual.discovered_regressions.len(), 3);
    assert_eq!(actual.routines.len(), 3);
    assert_eq!(actual.recommended_next_actions.len(), 5);
    assert!(
        actual
            .recommended_next_actions
            .iter()
            .any(|action| action == "Run checkout gates · run visual check at rev-2")
    );
    assert_eq!(actual.project_id, seeded.project_id);

    // A second trusted project sees only its own records.
    let other = core.crew_return_briefing(&seeded.other_project_id).unwrap();
    assert_eq!(other.unresolved_blockers.len(), 1);
    assert_eq!(other.unresolved_blockers[0].title, "stale_pr: github:pulls");
    assert_eq!(other.verified_outcomes.len(), 0);
    assert_eq!(other.discovered_regressions.len(), 0);
    assert!(other.routines.is_empty());
    assert_eq!(other.recommended_next_actions.len(), 1);

    // Empty trusted project: every bucket empty, no action, one timestamp.
    let empty_dir = dir.path().join("project-empty");
    std::fs::create_dir_all(&empty_dir).unwrap();
    let empty = fixtures::project(&core, &empty_dir.to_string_lossy(), "Empty", false);
    core.store.trust_project(&empty.id, "test").unwrap();
    let empty_briefing = core.crew_return_briefing(&empty.id).unwrap();
    assert!(empty_briefing.verified_outcomes.is_empty());
    assert!(empty_briefing.unresolved_blockers.is_empty());
    assert!(empty_briefing.decisions_needing_attention.is_empty());
    assert!(empty_briefing.discovered_regressions.is_empty());
    assert!(empty_briefing.paused_checkpoints.is_empty());
    assert!(empty_briefing.recommended_next_actions.is_empty());
    assert!(empty_briefing.routines.is_empty());
    assert!(is_rfc3339(&empty_briefing.generated_at));

    // Denied and missing states never return a partial briefing.
    assert!(matches!(
        core.crew_return_briefing(&seeded.untrusted_project_id),
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_return_briefing("missing-project"),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn extracted_candidate_matches_the_original_end_to_end_method() {
    let (core, dir) = open_core();
    let seeded = seed(&core, &dir);

    // The untouched original method (explicit legacy path) remains the independent fallback.
    let original = core
        .crew_return_briefing_original(&seeded.project_id)
        .unwrap();
    let mut expected: CrewReturnBriefing = expected_briefing(&core, &seeded.project_id);
    expected.generated_at.clone_from(&original.generated_at);
    assert_eq!(original, expected);

    // The extracted candidate reads the same frozen fixture with the same rules, at a fixed host
    // timestamp, through the narrow reader and snapshot loader the registered query uses.
    const CANDIDATE_AT: &str = "2026-12-17T00:00:00Z";
    let reader = crate::crew::briefing::kernel::BriefingReader::for_project(
        core.store.clone(),
        seeded.project_id.clone(),
    );
    let candidate = crate::crew::briefing::read::aggregate(
        crate::crew::briefing::kernel::load_snapshot(
            &reader,
            CANDIDATE_AT,
            &crate::plugins::kernel::CancelToken::new(),
        )
        .unwrap(),
    );
    let mut candidate_expected = expected;
    candidate_expected.generated_at = CANDIDATE_AT.to_owned();
    assert_eq!(candidate, candidate_expected);
}

#[test]
fn return_briefing_is_absent_when_crew_preview_is_off() {
    // Both the registered default path and the explicit legacy path must enforce the gate.
    for legacy in [false, true] {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_preview = false;
        cfg.crew_confine_workers = false;
        if legacy {
            cfg.kernel_reads.clear();
        }
        let core = Core::open(cfg).unwrap();
        let project = fixtures::project(&core, &dir.path().to_string_lossy(), "NoCrew", false);
        core.store.trust_project(&project.id, "test").unwrap();
        assert!(
            matches!(
                core.crew_return_briefing(&project.id),
                Err(CoreError::NotFound(_))
            ),
            "legacy={legacy}"
        );
    }
}
