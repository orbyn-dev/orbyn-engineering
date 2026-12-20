//! Story tests for Autonomous Engineering Maintenance & Continuous Verification (Phase 7).

mod design;

use orbyn_contracts::{FeatureHealthState, RegisterFeatureHealthRequest};

use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::crew::maintenance::MAX_REPAIR_ATTEMPTS_PER_REV;
use crate::error::CoreError;

fn open_core() -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    (Core::open(cfg).unwrap(), dir)
}

fn trusted_project(core: &Core, dir: &crate::testing::TempDir) -> String {
    let project = fixtures::project(core, &dir.path().to_string_lossy(), "MaintProj", false);
    core.store.trust_project(&project.id, "test").unwrap();
    project.id
}

#[test]
fn seeded_regression_progresses_verified_at_risk_invalidated_restored() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);

    let auth = core
        .register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "auth-flow".into(),
                title: "Auth Login Flow".into(),
                bound_decision_ids: vec!["dec-auth".into()],
                bound_check_ids: vec!["check-auth".into()],
                bound_paths: vec!["src/auth".into()],
                bound_design_frames: vec!["frame-login".into()],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://auth-rev1".into()),
            },
        )
        .unwrap();
    assert_eq!(auth.health_state, FeatureHealthState::Verified);

    let unrelated = core
        .register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "billing-flow".into(),
                title: "Billing Flow".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["check-billing".into()],
                bound_paths: vec!["src/billing".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://billing-rev1".into()),
            },
        )
        .unwrap();
    assert_eq!(unrelated.health_state, FeatureHealthState::Verified);

    // 1. Change in src/auth/session.rs selectively marks only auth-flow AtRisk.
    let at_risk = core
        .mark_features_at_risk_for_change(&project_id, &["src/auth/session.rs".into()], &[], &[])
        .unwrap();
    assert_eq!(at_risk.len(), 1);
    assert_eq!(at_risk[0].id, auth.id);
    assert_eq!(at_risk[0].health_state, FeatureHealthState::AtRisk);

    // Unrelated feature stays Verified.
    let state = core.crew_maintenance_state(&project_id).unwrap();
    let billing_now = state
        .features
        .iter()
        .find(|f| f.id == unrelated.id)
        .unwrap();
    assert_eq!(billing_now.health_state, FeatureHealthState::Verified);

    // 2. Revalidation fails -> Invalidated.
    let invalidated = core
        .record_feature_revalidation(
            &project_id,
            &auth.id,
            "rev-2",
            false,
            Some("artifact://auth-rev2-fail"),
        )
        .unwrap();
    assert_eq!(invalidated.health_state, FeatureHealthState::Invalidated);
    assert_eq!(
        invalidated.evidence_uri.as_deref(),
        Some("artifact://auth-rev2-fail")
    );

    // 3. Model confidence without evidence_uri CANNOT restore a feature (fail closed!).
    assert!(matches!(
        core.record_feature_revalidation(&project_id, &auth.id, "rev-3", true, None),
        Err(CoreError::Invalid(_))
    ));

    // 4. Deterministic passing revalidation with evidence_uri -> Restored.
    let restored = core
        .record_feature_revalidation(
            &project_id,
            &auth.id,
            "rev-3",
            true,
            Some("artifact://auth-rev3-pass"),
        )
        .unwrap();
    assert_eq!(restored.health_state, FeatureHealthState::Restored);
    assert_eq!(restored.verified_revision.as_deref(), Some("rev-3"));
    assert_eq!(restored.repair_attempts_for_rev, 0);
}

#[test]
fn repair_loop_cap_and_watcher_disable_preserves_evidence() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);

    let feat = core
        .register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "search-index".into(),
                title: "Search Index".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["check-search".into()],
                bound_paths: vec!["src/search".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-10".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://search-rev10".into()),
            },
        )
        .unwrap();

    // Seed failure -> Invalidated.
    core.record_feature_revalidation(
        &project_id,
        &feat.id,
        "rev-11",
        false,
        Some("artifact://search-rev11-fail"),
    )
    .unwrap();

    // Bounded repair proposals: attempt 1 and attempt 2 allowed, both require independent review.
    let d1 = core
        .request_bounded_repair(&project_id, &feat.id, "rev-11")
        .unwrap();
    assert!(d1.allowed);
    assert_eq!(d1.attempts_for_revision, 1);
    assert_eq!(d1.max_attempts, MAX_REPAIR_ATTEMPTS_PER_REV);
    assert!(d1.requires_independent_review);

    let d2 = core
        .request_bounded_repair(&project_id, &feat.id, "rev-11")
        .unwrap();
    assert!(d2.allowed);
    assert_eq!(d2.attempts_for_revision, 2);
    assert!(d2.requires_independent_review);

    // Attempt 3 is capped (prevents infinite repair loops).
    let d3 = core
        .request_bounded_repair(&project_id, &feat.id, "rev-11")
        .unwrap();
    assert!(!d3.allowed);
    assert_eq!(d3.attempts_for_revision, 2);

    // A new failing revision gets fresh repair attempts (scoped per repair_revision),
    // while the same new revision stays capped at 2.
    let d_new_1 = core
        .request_bounded_repair(&project_id, &feat.id, "rev-11b")
        .unwrap();
    assert!(d_new_1.allowed);
    assert_eq!(d_new_1.attempts_for_revision, 1);

    let d_new_2 = core
        .request_bounded_repair(&project_id, &feat.id, "rev-11b")
        .unwrap();
    assert!(d_new_2.allowed);
    assert_eq!(d_new_2.attempts_for_revision, 2);

    let d_new_3 = core
        .request_bounded_repair(&project_id, &feat.id, "rev-11b")
        .unwrap();
    assert!(!d_new_3.allowed);
    assert_eq!(d_new_3.attempts_for_revision, 2);

    // Disabling the watcher preserves ALL evidence and health state!
    let disabled = core
        .set_feature_watcher_enabled(&project_id, &feat.id, false)
        .unwrap();
    assert!(!disabled.watcher_enabled);
    assert_eq!(disabled.health_state, FeatureHealthState::Invalidated);
    assert_eq!(disabled.verified_revision.as_deref(), Some("rev-10"));
    assert_eq!(
        disabled.evidence_uri.as_deref(),
        Some("artifact://search-rev11-fail")
    );
    assert!(disabled.last_checked_at.is_some());

    // Restoring and then changing a bound path while watcher is disabled leaves it untouched.
    let restored = core
        .record_feature_revalidation(
            &project_id,
            &feat.id,
            "rev-12",
            true,
            Some("artifact://search-rev12-pass"),
        )
        .unwrap();
    assert_eq!(restored.health_state, FeatureHealthState::Restored);
    assert!(!restored.watcher_enabled);

    let affected = core
        .mark_features_at_risk_for_change(&project_id, &["src/search/query.rs".into()], &[], &[])
        .unwrap();
    assert!(affected.is_empty());
}

#[test]
fn register_feature_health_rejects_verified_without_evidence_uri() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);

    // Initial registration with verified_revision but no evidence_uri is refused.
    assert!(matches!(
        core.register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "payments".into(),
                title: "Payments".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["check-pay".into()],
                bound_paths: vec!["src/payments".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: None,
            },
        ),
        Err(CoreError::Invalid(_))
    ));

    // Register with real evidence, invalidate it, then verify re-registering without
    // evidence_uri cannot overwrite Invalidated -> Verified.
    let feat = core
        .register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "payments".into(),
                title: "Payments".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["check-pay".into()],
                bound_paths: vec!["src/payments".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://pay-v1".into()),
            },
        )
        .unwrap();
    core.record_feature_revalidation(
        &project_id,
        &feat.id,
        "rev-2",
        false,
        Some("artifact://pay-v2-fail"),
    )
    .unwrap();

    assert!(matches!(
        core.register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "payments".into(),
                title: "Payments".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec!["check-pay".into()],
                bound_paths: vec!["src/payments".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-2".into()),
                watcher_enabled: Some(true),
                evidence_uri: None,
            },
        ),
        Err(CoreError::Invalid(_))
    ));
}

#[test]
fn batch_watcher_toggle_preserves_health_state_and_evidence() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let register = |key: &str, paths: &[&str]| {
        core.register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: key.into(),
                title: key.into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec![],
                bound_paths: paths.iter().map(|p| (*p).to_owned()).collect(),
                bound_design_frames: vec![],
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://one".into()),
            },
        )
        .unwrap()
    };
    let first = register("sem", &["src/auth/session.rs"]);
    let second = register("design", &["src/theme.ts"]);

    let paused = core
        .set_all_feature_watchers_enabled(&project_id, false)
        .unwrap();
    assert!(
        paused
            .features
            .iter()
            .all(|feature| !feature.watcher_enabled)
    );
    assert!(
        paused
            .features
            .iter()
            .all(|feature| feature.health_state == FeatureHealthState::Verified)
    );
    assert!(
        paused
            .features
            .iter()
            .all(|feature| feature.evidence_uri.as_deref() == Some("artifact://one"))
    );
    let resumed = core
        .set_all_feature_watchers_enabled(&project_id, true)
        .unwrap();
    assert!(
        resumed
            .features
            .iter()
            .all(|feature| feature.watcher_enabled)
    );
    assert_eq!(
        core.store
            .get_crew_feature_health(&project_id, &first.id)
            .unwrap()
            .health_state,
        FeatureHealthState::Verified
    );
    assert_eq!(
        core.store
            .get_crew_feature_health(&project_id, &second.id)
            .unwrap()
            .health_state,
        FeatureHealthState::Verified
    );
}

#[test]
fn bounded_repair_creates_a_proposal_and_inbox_item_until_restored() {
    use orbyn_contracts::NeedsYouKind;
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let feat = core
        .register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: "search-index".into(),
                title: "Search Index".into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec![],
                bound_paths: vec!["src/search".into()],
                bound_design_frames: vec![],
                verified_revision: Some("rev-10".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://search-rev10".into()),
            },
        )
        .unwrap();
    core.record_feature_revalidation(
        &project_id,
        &feat.id,
        "rev-11",
        false,
        Some("artifact://fail"),
    )
    .unwrap();
    let decision = core
        .request_bounded_repair(&project_id, &feat.id, "rev-11")
        .unwrap();
    assert!(decision.allowed);
    let proposal_id = decision.proposal_id.expect("proposal id");
    let proposals = core.list_feature_repair_proposals(&project_id).unwrap();
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].id, proposal_id);
    assert_eq!(proposals[0].attempt, 1);

    // Pausing the watcher preserves the proposal and its Inbox item; only passing
    // revalidation closes it.
    core.set_feature_watcher_enabled(&project_id, &feat.id, false)
        .unwrap();
    assert_eq!(
        core.list_feature_repair_proposals(&project_id)
            .unwrap()
            .iter()
            .map(|proposal| proposal.id.as_str())
            .collect::<Vec<_>>(),
        vec![proposal_id.as_str()]
    );
    let inbox = core.crew_needs_you().unwrap();
    let item = inbox
        .items
        .iter()
        .find(|item| item.kind == NeedsYouKind::RepairProposal)
        .expect("repair proposal inbox item");
    assert_eq!(item.id, proposal_id);
    assert_eq!(item.project_id.as_deref(), Some(project_id.as_str()));
    assert_eq!(item.name.as_deref(), Some("Search Index"));
    core.set_feature_watcher_enabled(&project_id, &feat.id, true)
        .unwrap();

    core.record_feature_revalidation(
        &project_id,
        &feat.id,
        "rev-12",
        true,
        Some("artifact://pass"),
    )
    .unwrap();
    assert!(
        core.list_feature_repair_proposals(&project_id)
            .unwrap()
            .is_empty()
    );
    let inbox = core.crew_needs_you().unwrap();
    assert!(
        inbox
            .items
            .iter()
            .all(|item| item.kind != NeedsYouKind::RepairProposal)
    );
}

#[test]
fn live_drift_producers_are_selective() {
    let (core, dir) = open_core();
    let project_id = trusted_project(&core, &dir);
    let register = |key: &str, paths: &[&str], frames: &[&str]| {
        core.register_feature_health(
            &project_id,
            RegisterFeatureHealthRequest {
                feature_key: key.into(),
                title: key.into(),
                bound_decision_ids: vec![],
                bound_check_ids: vec![],
                bound_paths: paths.iter().map(|p| (*p).to_owned()).collect(),
                bound_design_frames: frames.iter().map(|f| (*f).to_owned()).collect(),
                verified_revision: Some("rev-1".into()),
                watcher_enabled: Some(true),
                evidence_uri: Some("artifact://one".into()),
            },
        )
        .unwrap()
    };
    let sem = register("sem", &["src/auth/session.rs"], &[]);
    let design = register("design", &[], &["frame-login"]);
    let dependency = register("dependency", &["Cargo.lock"], &[]);

    let affected = core
        .record_semantic_impact_drift(&project_id, &["src/auth/session.rs".into()])
        .unwrap();
    assert_eq!(affected.len(), 1);
    assert_eq!(affected[0].id, sem.id);
    assert_eq!(
        core.store
            .get_crew_feature_health(&project_id, &design.id)
            .unwrap()
            .health_state,
        FeatureHealthState::Verified
    );

    let affected = core
        .record_design_frame_change(&project_id, &["frame-login".into()], "design-rev-2")
        .unwrap();
    assert_eq!(affected.len(), 1);
    assert_eq!(affected[0].id, design.id);

    let affected = core
        .record_dependency_change(&project_id, "serde", Some("cargo"), "dep-rev-2")
        .unwrap();
    assert_eq!(affected.len(), 1);
    assert_eq!(affected[0].id, dependency.id);
    assert_eq!(
        core.store
            .get_crew_feature_health(&project_id, &dependency.id)
            .unwrap()
            .health_state,
        FeatureHealthState::AtRisk
    );
}
