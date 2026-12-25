//! Story tests for LLM-free Crew Return Briefing (Phase 6).

mod frozen;
mod kernel;
mod kernel_hardening;
mod read_model;

use orbyn_contracts::{
    AlwaysOnObservationKind, AttachDecisionEvidenceRequest, CheckpointStatus,
    CreateRoutineChainRequest, CrewDecisionScopeInput, DecisionEvidenceCheckKind,
    DecisionEvidenceResult, DecisionScopeKind, RecordDecisionRequest, RecordObservationRequest,
    RegisterFeatureHealthRequest, ReplaySafetyClass, RoutineActionKind, RoutineTriggerKind,
    RoutineTriggerOutcome, SaveCheckpointRequest,
};

use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::CoreError;

fn open_core() -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    (Core::open(cfg).unwrap(), dir)
}

#[test]
fn return_briefing_aggregates_all_sources_with_zero_llm_calls() {
    let (core, dir) = open_core();
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "BriefingProj", false);

    // Untrusted project is rejected fail-closed.
    assert!(matches!(
        core.crew_return_briefing(&project.id),
        Err(CoreError::FolderUntrusted)
    ));

    core.store.trust_project(&project.id, "test").unwrap();

    // 1. Seed a challenged/contradicted decision -> decisions_needing_attention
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
                scopes: Some(vec![CrewDecisionScopeInput {
                    scope_kind: DecisionScopeKind::RepoPath,
                    scope_value: "src/auth".into(),
                }]),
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

    // 2. Seed a paused worker checkpoint -> paused_checkpoints
    let cp = core
        .crew_save_worker_checkpoint(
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

    // 3. Seed an open regression observation and an open blocker observation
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

    // 4. Seed one verified feature and one invalidated feature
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
    let auth_feat = core
        .register_feature_health(
            &project.id,
            RegisterFeatureHealthRequest {
                feature_key: "auth-login".into(),
                title: "Auth Login".into(),
                bound_decision_ids: vec![decision.id.clone()],
                bound_check_ids: vec!["e2e-auth".into()],
                bound_paths: vec!["src/auth".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://auth-v1".into()),
            },
        )
        .unwrap();
    core.record_feature_revalidation(
        &project.id,
        &auth_feat.id,
        "rev-2",
        false,
        Some("artifact://auth-fail"),
    )
    .unwrap();

    // 5. Seed a routine chain paused for approval -> unresolved_blockers
    let routine = core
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
    let outcome = core
        .trigger_routine_chain(&project.id, &routine.id, "rev-2", 0, 14, false)
        .unwrap();
    assert_eq!(outcome, RoutineTriggerOutcome::PausedForApproval);

    // Build Return Briefing (pure SQLite, 0 LLM calls)
    let briefing = core.crew_return_briefing(&project.id).unwrap();
    assert_eq!(briefing.project_id, project.id);
    assert_eq!(briefing.decisions_needing_attention.len(), 1);
    assert_eq!(briefing.decisions_needing_attention[0].id, decision.id);

    assert_eq!(briefing.paused_checkpoints.len(), 1);
    assert_eq!(briefing.paused_checkpoints[0].id, cp.id);

    assert!(
        briefing
            .verified_outcomes
            .iter()
            .any(|item| item.source == "feature_health" && item.title == "Checkout Flow")
    );
    assert_eq!(briefing.discovered_regressions.len(), 2);
    assert_eq!(briefing.unresolved_blockers.len(), 2);
    assert_eq!(briefing.routines.len(), 1);
    assert!(briefing.recommended_next_actions.len() >= 4);
}
