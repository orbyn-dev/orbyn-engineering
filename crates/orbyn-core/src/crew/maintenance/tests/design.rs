//! Design-frame change producer and DesignDrift observation routing tests.

use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind, AlwaysOnObservationStatus,
    CreateRoutineChainRequest, CrewDecisionScopeInput, CrewFeatureHealth, DecisionScopeKind,
    FeatureHealthState, RecordDecisionRequest, RegisterFeatureHealthRequest, RoutineActionKind,
    RoutineReceiptStatus, RoutineTriggerKind,
};

use super::{open_core, trusted_project};
use crate::app::Core;

fn register(
    core: &Core,
    project_id: &str,
    key: &str,
    frame: &str,
    decisions: &[String],
    enabled: bool,
) -> CrewFeatureHealth {
    core.register_feature_health(
        project_id,
        RegisterFeatureHealthRequest {
            feature_key: key.into(),
            title: key.into(),
            bound_decision_ids: decisions.to_vec(),
            bound_check_ids: vec![],
            bound_paths: vec![],
            bound_design_frames: vec![frame.into()],
            verified_revision: Some("rev-1".into()),
            watcher_enabled: Some(enabled),
            evidence_uri: Some("artifact://one".into()),
        },
    )
    .unwrap()
}

fn health(core: &Core, project_id: &str, id: &str) -> FeatureHealthState {
    core.store
        .get_crew_feature_health(project_id, id)
        .unwrap()
        .health_state
}

fn only_observation(core: &Core, project_id: &str) -> AlwaysOnObservation {
    core.store
        .list_always_on_observations(project_id)
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
}

#[test]
fn two_frame_design_change_marks_both_features_and_routes_routine_once() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let login = register(&core, &project_id, "login", "frame-login", &[], true);
    let checkout = register(&core, &project_id, "checkout", "frame-checkout", &[], true);
    let paused = register(&core, &project_id, "paused", "frame-login", &[], false);
    let other = register(&core, &project_id, "other", "frame-billing", &[], true);
    let routine = core
        .create_crew_routine_chain(
            &project_id,
            CreateRoutineChainRequest {
                name: "Compare design drift".into(),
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

    let affected = core
        .record_design_frame_change(
            &project_id,
            &["frame-login".into(), "frame-checkout".into()],
            "design-rev-2",
        )
        .unwrap();
    assert_eq!(affected.len(), 2);
    let ids: Vec<&str> = affected.iter().map(|feature| feature.id.as_str()).collect();
    assert!(ids.contains(&login.id.as_str()) && ids.contains(&checkout.id.as_str()));
    assert!(
        affected
            .iter()
            .all(|feature| feature.health_state == FeatureHealthState::AtRisk)
    );
    let state = |id: &str| health(&core, &project_id, id);
    assert_eq!(state(&paused.id), FeatureHealthState::Verified);
    assert_eq!(state(&other.id), FeatureHealthState::Verified);
    let observations = core.store.list_always_on_observations(&project_id).unwrap();
    assert_eq!(observations.len(), 2);
    assert!(observations.iter().all(|observation| {
        observation.kind == AlwaysOnObservationKind::DesignDrift
            && observation.revision == "design-rev-2"
            && observation.status == AlwaysOnObservationStatus::Open
    }));
    let keys: Vec<&str> = observations
        .iter()
        .map(|observation| observation.source_key.as_str())
        .collect();
    assert!(keys.contains(&"frame-login") && keys.contains(&"frame-checkout"));
    let receipt = core
        .store
        .get_crew_routine_receipt(&project_id, &routine.id, "design-rev-2")
        .unwrap()
        .expect("DesignChange routine receipt");
    assert_eq!(receipt.status, RoutineReceiptStatus::Completed);

    // Bounded frame input rejects more than MAX_BOUND_ITEMS frames before any mutation.
    let too_many = vec!["frame".to_owned(); 65];
    assert!(
        core.record_design_frame_change(&project_id, &too_many, "design-rev-4")
            .is_err()
    );
}

#[test]
fn design_drift_observation_marks_decision_bound_feature() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let decision = core
        .crew_record_decision(
            &project_id,
            RecordDecisionRequest {
                domain: "design".into(),
                setting_key: None,
                title: "Login frame".into(),
                rule_summary: "Keep login frame layout".into(),
                choice_kind: "policy".into(),
                rationale: None,
                assumptions: None,
                invalidation_conditions: None,
                source_kind: None,
                source_ref_id: None,
                origin_revision: Some("rev-1".into()),
                scopes: Some(vec![CrewDecisionScopeInput {
                    scope_kind: DecisionScopeKind::DesignFrame,
                    scope_value: "login".into(),
                }]),
            },
        )
        .unwrap();
    let feature = register(
        &core,
        &project_id,
        "decision-bound",
        "frame-other",
        std::slice::from_ref(&decision.id),
        true,
    );
    let affected = core
        .record_design_frame_change(&project_id, &["login".into()], "design-rev-5")
        .unwrap();
    assert_eq!(affected.len(), 1);
    assert_eq!(affected[0].id, feature.id);
    let observation = only_observation(&core, &project_id);
    assert!(observation.affected_decision_ids.contains(&decision.id));
}

#[test]
fn repeated_design_frame_change_does_not_override_restore_or_dismissal() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let feature = register(&core, &project_id, "login", "frame-login", &[], true);
    let frame = ["frame-login".to_owned()];
    assert_eq!(
        core.record_design_frame_change(&project_id, &frame, "design-rev-6")
            .unwrap()
            .len(),
        1
    );
    core.record_feature_revalidation(
        &project_id,
        &feature.id,
        "rev-2",
        true,
        Some("artifact://restored"),
    )
    .unwrap();
    let state = |id: &str| health(&core, &project_id, id);
    assert_eq!(state(&feature.id), FeatureHealthState::Restored);

    // A retried/backfilled identical observation is unchanged and must not override the newer restore.
    assert!(
        core.record_design_frame_change(&project_id, &frame, "design-rev-6")
            .unwrap()
            .is_empty()
    );
    assert_eq!(state(&feature.id), FeatureHealthState::Restored);

    // A dismissed observation stays dismissed on retry and still does not override the restore.
    let observation = only_observation(&core, &project_id);
    core.crew_dismiss_always_on_observation(&project_id, &observation.id)
        .unwrap();
    assert!(
        core.record_design_frame_change(&project_id, &frame, "design-rev-6")
            .unwrap()
            .is_empty()
    );
    assert_eq!(state(&feature.id), FeatureHealthState::Restored);
    assert_eq!(
        only_observation(&core, &project_id).status,
        AlwaysOnObservationStatus::Dismissed
    );
}

#[test]
fn dependency_change_dedup_dismissal_and_bound_decisions() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);

    let decision = core
        .crew_record_decision(
            &project_id,
            RecordDecisionRequest {
                domain: "dependencies".into(),
                setting_key: None,
                title: "Pin serde major version".into(),
                rule_summary: "Keep serde compatible with cargo manifest".into(),
                choice_kind: "policy".into(),
                rationale: None,
                assumptions: None,
                invalidation_conditions: None,
                source_kind: None,
                source_ref_id: None,
                origin_revision: Some("rev-1".into()),
                scopes: Some(vec![CrewDecisionScopeInput {
                    scope_kind: DecisionScopeKind::RepoPath,
                    scope_value: "Cargo.toml".into(),
                }]),
            },
        )
        .unwrap();

    let path_feature = core
        .register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "cargo-build".into(),
                title: "Cargo build".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["check-cargo".into()],
                bound_paths: vec!["Cargo.toml".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://cargo-rev1".into()),
            },
        )
        .unwrap();
    let decision_feature = core
        .register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "wire-compat".into(),
                title: "Wire compatibility".into(),
                bound_decision_ids: vec![decision.id.clone()],
                bound_check_ids: vec!["check-wire".into()],
                bound_paths: vec!["src/wire.rs".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://wire-rev1".into()),
            },
        )
        .unwrap();

    // First dependency change challenges both the manifest-bound and decision-bound features.
    let affected = core
        .record_dependency_change(&project_id, "serde", Some("cargo"), "1.0.210")
        .unwrap();
    let affected_ids: Vec<&str> = affected.iter().map(|f| f.id.as_str()).collect();
    assert!(
        affected_ids.contains(&path_feature.id.as_str()),
        "{affected_ids:?}"
    );
    assert!(
        affected_ids.contains(&decision_feature.id.as_str()),
        "decision-bound feature must be returned: {affected_ids:?}"
    );
    assert_eq!(
        health(&core, &project_id, &path_feature.id),
        FeatureHealthState::AtRisk
    );
    assert_eq!(
        health(&core, &project_id, &decision_feature.id),
        FeatureHealthState::AtRisk
    );

    // Restore both features.
    for id in [&path_feature.id, &decision_feature.id] {
        core.record_feature_revalidation(
            &project_id,
            id,
            "rev-2",
            true,
            Some("artifact://restored"),
        )
        .unwrap();
        assert_eq!(health(&core, &project_id, id), FeatureHealthState::Restored);
    }

    // Duplicate dependency change must NOT flip Restored features back to AtRisk.
    assert!(
        core.record_dependency_change(&project_id, "serde", Some("cargo"), "1.0.210")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        health(&core, &project_id, &path_feature.id),
        FeatureHealthState::Restored
    );
    assert_eq!(
        health(&core, &project_id, &decision_feature.id),
        FeatureHealthState::Restored
    );

    // Dismissed observation must also stay ignored on retry.
    let obs = only_observation(&core, &project_id);
    core.crew_dismiss_always_on_observation(&project_id, &obs.id)
        .unwrap();
    assert!(
        core.record_dependency_change(&project_id, "serde", Some("cargo"), "1.0.210")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        health(&core, &project_id, &path_feature.id),
        FeatureHealthState::Restored
    );
    assert_eq!(
        health(&core, &project_id, &decision_feature.id),
        FeatureHealthState::Restored
    );
}
