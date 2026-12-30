//! Pure aggregation tests for the Return Briefing read model.
//!
//! Every fixture is an explicit in-memory snapshot with fixed ids and timestamps; no database or
//! clock participates. The expected wire value states the documented buckets, ordering, severities,
//! deduplication and action order.

use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind, AlwaysOnObservationStatus, BriefingItem,
    CheckpointStatus, CrewDecision, CrewDecisionVersion, CrewFeatureHealth, CrewRoutineChain,
    CrewRoutineReceipt, CrewWorkerCheckpoint, DecisionLifecycleState, DecisionSourceKind,
    FeatureHealthState, ReplaySafetyClass, RoutineActionKind, RoutineReceiptStatus,
    RoutineTriggerKind,
};

use super::super::read::{BriefingSnapshot, aggregate};

const PROJECT: &str = "project-1";
const AT: &str = "2026-12-17T00:00:00Z";

fn decision(
    id: &str,
    title: &str,
    rule: &str,
    state: DecisionLifecycleState,
    updated_at: &str,
    deleted: bool,
) -> CrewDecision {
    let version = CrewDecisionVersion {
        id: format!("{id}-v1"),
        decision_id: id.to_owned(),
        version_num: 1,
        predecessor_version_id: None,
        rule_summary: rule.to_owned(),
        choice_kind: "policy".into(),
        rationale: String::new(),
        assumptions: vec![],
        invalidation_conditions: vec![],
        lifecycle_state: state,
        source_kind: DecisionSourceKind::PersonDirect,
        source_ref_id: None,
        origin_revision: "rev-1".into(),
        approved_by: "person".into(),
        created_at: updated_at.to_owned(),
        scopes: vec![],
        evidence: vec![],
    };
    CrewDecision {
        id: id.to_owned(),
        project_id: PROJECT.to_owned(),
        domain: "test".into(),
        setting_key: None,
        title: title.to_owned(),
        current_version_id: Some(version.id.clone()),
        current_version: Some(version.clone()),
        versions: vec![version],
        created_at: updated_at.to_owned(),
        updated_at: updated_at.to_owned(),
        deleted_at: deleted.then(|| "2026-12-17T00:00:01Z".to_owned()),
    }
}

fn paused_checkpoint(id: &str, reason: Option<&str>) -> CrewWorkerCheckpoint {
    CrewWorkerCheckpoint {
        id: id.to_owned(),
        project_id: PROJECT.to_owned(),
        run_id: format!("run-{id}"),
        bot_id: "bot".into(),
        thread_id: None,
        objective: format!("objective-{id}"),
        completed_steps: vec![],
        changed_files: vec![],
        assumptions: vec![],
        remaining_tasks: vec![],
        verified_evidence: vec![],
        checkpoint_ref: None,
        replay_safety: ReplaySafetyClass::AfterAccept,
        interruption_reason: reason.map(str::to_owned),
        status: CheckpointStatus::PausedForOwner,
        created_at: "2026-12-16T00:00:00Z".into(),
        updated_at: format!("2026-12-16T00:00:0{}Z", id.chars().last().unwrap_or('0')),
    }
}

fn observation(
    id: &str,
    kind: AlwaysOnObservationKind,
    status: AlwaysOnObservationStatus,
    resolved_at: Option<&str>,
) -> AlwaysOnObservation {
    AlwaysOnObservation {
        id: id.to_owned(),
        project_id: PROJECT.to_owned(),
        kind,
        source_key: format!("source-{id}"),
        revision: format!("revision-{id}"),
        dedup_key: format!("dedup-{id}"),
        summary: format!("summary-{id}"),
        affected_decision_ids: vec![],
        evidence_uri: None,
        status,
        first_seen_at: "2026-12-15T00:00:00Z".into(),
        last_seen_at: format!("2026-12-15T00:00:0{}Z", id.chars().last().unwrap_or('0')),
        resolved_at: resolved_at.map(str::to_owned),
    }
}

fn feature(
    id: &str,
    key: &str,
    state: FeatureHealthState,
    revision: Option<&str>,
    evidence_uri: Option<&str>,
    repairs: u32,
    updated_at: &str,
) -> CrewFeatureHealth {
    CrewFeatureHealth {
        id: id.to_owned(),
        project_id: PROJECT.to_owned(),
        feature_key: key.to_owned(),
        title: format!("Feature {key}"),
        health_state: state,
        bound_decision_ids: vec![],
        bound_check_ids: vec![],
        bound_paths: vec![],
        bound_design_frames: vec![],
        verified_revision: revision.map(str::to_owned),
        last_checked_at: None,
        repair_attempts_for_rev: repairs,
        watcher_enabled: true,
        evidence_uri: evidence_uri.map(str::to_owned),
        created_at: "2026-12-14T00:00:00Z".into(),
        updated_at: updated_at.to_owned(),
    }
}

fn routine(id: &str, name: &str, action: RoutineActionKind, enabled: bool) -> CrewRoutineChain {
    CrewRoutineChain {
        id: id.to_owned(),
        project_id: PROJECT.to_owned(),
        name: name.to_owned(),
        trigger_kind: RoutineTriggerKind::CiFailure,
        next_routine_id: None,
        action_kind: action,
        requires_approval: false,
        quiet_hours_start: None,
        quiet_hours_end: None,
        enabled,
        created_by: "person".into(),
        created_at: "2026-12-14T00:00:00Z".into(),
        updated_at: "2026-12-14T00:00:00Z".into(),
    }
}

fn receipt(
    routine_id: &str,
    revision: &str,
    hop_count: u32,
    status: RoutineReceiptStatus,
    recorded_at: &str,
) -> CrewRoutineReceipt {
    CrewRoutineReceipt {
        routine_id: routine_id.to_owned(),
        project_id: PROJECT.to_owned(),
        source_revision: revision.to_owned(),
        hop_count,
        status,
        recorded_at: recorded_at.to_owned(),
    }
}

fn item(
    id: &str,
    source: &str,
    title: &str,
    summary: &str,
    severity: &str,
    reference_id: Option<&str>,
    updated_at: &str,
) -> BriefingItem {
    BriefingItem {
        id: id.to_owned(),
        source: source.to_owned(),
        title: title.to_owned(),
        summary: summary.to_owned(),
        severity: severity.to_owned(),
        reference_id: reference_id.map(str::to_owned),
        updated_at: updated_at.to_owned(),
    }
}

fn full_snapshot() -> BriefingSnapshot {
    let mut decisions = vec![
        decision(
            "d-contradicted",
            "D1",
            "rule-d1",
            DecisionLifecycleState::Contradicted,
            "2026-12-16T00:00:03Z",
            false,
        ),
        decision(
            "d-challenged",
            "D2",
            "rule-d2",
            DecisionLifecycleState::Challenged,
            "2026-12-16T00:00:02Z",
            false,
        ),
        decision(
            "d-revalidated",
            "D3",
            "rule-d3",
            DecisionLifecycleState::Revalidated,
            "2026-12-16T00:00:01Z",
            false,
        ),
        decision(
            "d-active",
            "D4",
            "rule-d4",
            DecisionLifecycleState::Recorded,
            "2026-12-16T00:00:00Z",
            false,
        ),
        decision(
            "d-deleted",
            "D5",
            "rule-d5",
            DecisionLifecycleState::Contradicted,
            "2026-12-16T00:00:00Z",
            true,
        ),
    ];
    // A repeated record must not appear twice in its bucket.
    let duplicate = decisions[0].clone();
    decisions.push(duplicate);

    let mut checkpoints = vec![
        paused_checkpoint("cp-1", Some("rate limit")),
        paused_checkpoint("cp-2", None),
    ];
    checkpoints.push(CrewWorkerCheckpoint {
        id: "cp-done".into(),
        project_id: PROJECT.into(),
        run_id: "run-cp-done".into(),
        bot_id: "bot".into(),
        thread_id: None,
        objective: "Ship export".into(),
        completed_steps: vec!["a".into(), "b".into()],
        changed_files: vec![],
        assumptions: vec![],
        remaining_tasks: vec![],
        verified_evidence: vec![],
        checkpoint_ref: None,
        replay_safety: ReplaySafetyClass::AfterAccept,
        interruption_reason: None,
        status: CheckpointStatus::Completed,
        created_at: "2026-12-16T00:00:00Z".into(),
        updated_at: "2026-12-16T00:00:04Z".into(),
    });
    let observations = vec![
        observation(
            "obs-1",
            AlwaysOnObservationKind::CiFailure,
            AlwaysOnObservationStatus::Open,
            None,
        ),
        observation(
            "obs-2",
            AlwaysOnObservationKind::DependencyCompat,
            AlwaysOnObservationStatus::Open,
            None,
        ),
        observation(
            "obs-4",
            AlwaysOnObservationKind::FlakyTest,
            AlwaysOnObservationStatus::Resolved,
            Some("2026-12-16T00:00:06Z"),
        ),
        observation(
            "obs-5",
            AlwaysOnObservationKind::PerfRegression,
            AlwaysOnObservationStatus::Resolved,
            None,
        ),
    ];

    let features = vec![
        feature(
            "f-verified",
            "checkout",
            FeatureHealthState::Verified,
            Some("rev-2"),
            Some("artifact://one"),
            0,
            "2026-12-16T00:00:07Z",
        ),
        feature(
            "f-at-risk",
            "billing",
            FeatureHealthState::AtRisk,
            None,
            None,
            2,
            "2026-12-16T00:00:09Z",
        ),
        feature(
            "f-invalidated",
            "auth",
            FeatureHealthState::Invalidated,
            Some("rev-1"),
            Some("artifact://three"),
            1,
            "2026-12-16T00:00:10Z",
        ),
    ];

    let routines = vec![
        routine(
            "r-enabled",
            "Enabled routine",
            RoutineActionKind::RunVisualCheck,
            true,
        ),
        routine(
            "r-disabled",
            "Disabled routine",
            RoutineActionKind::PrepareLinkedPr,
            false,
        ),
    ];

    let paused_receipts = vec![
        receipt(
            "r-enabled",
            "rev-1",
            1,
            RoutineReceiptStatus::PausedForApproval,
            "2026-12-16T00:00:11Z",
        ),
        receipt(
            "r-missing",
            "rev-2",
            0,
            RoutineReceiptStatus::PausedForApproval,
            "2026-12-16T00:00:12Z",
        ),
    ];
    let dispatched_receipts = vec![
        receipt(
            "r-enabled",
            "rev-3",
            0,
            RoutineReceiptStatus::Dispatched,
            "2026-12-16T00:00:13Z",
        ),
        receipt(
            "r-disabled",
            "rev-4",
            0,
            RoutineReceiptStatus::Dispatched,
            "2026-12-16T00:00:14Z",
        ),
        receipt(
            "r-unknown",
            "rev-5",
            0,
            RoutineReceiptStatus::Dispatched,
            "2026-12-16T00:00:15Z",
        ),
    ];

    BriefingSnapshot {
        project_id: PROJECT.into(),
        decisions,
        checkpoints,
        observations,
        features,
        routines,
        paused_receipts,
        dispatched_receipts,
        maintenance_jobs: vec![],
        generated_at: AT.into(),
    }
}

#[test]
fn aggregation_maps_every_bucket_with_fixed_order_severity_and_deduplication() {
    let briefing = aggregate(full_snapshot());

    assert_eq!(briefing.project_id, PROJECT);
    assert_eq!(briefing.generated_at, AT);

    assert_eq!(
        briefing.decisions_needing_attention,
        vec![
            item(
                "d-contradicted",
                "decision",
                "D1",
                "rule-d1",
                "critical",
                Some("d-contradicted-v1"),
                "2026-12-16T00:00:03Z"
            ),
            item(
                "d-challenged",
                "decision",
                "D2",
                "rule-d2",
                "warning",
                Some("d-challenged-v1"),
                "2026-12-16T00:00:02Z"
            ),
        ]
    );
    assert_eq!(
        briefing.paused_checkpoints,
        vec![
            item(
                "cp-1",
                "checkpoint",
                "objective-cp-1",
                "rate limit",
                "warning",
                Some("run-cp-1"),
                "2026-12-16T00:00:01Z"
            ),
            item(
                "cp-2",
                "checkpoint",
                "objective-cp-2",
                "Paused for owner reconciliation.",
                "warning",
                Some("run-cp-2"),
                "2026-12-16T00:00:02Z"
            ),
        ]
    );
    assert_eq!(
        briefing.unresolved_blockers,
        vec![
            item(
                "obs-2",
                "observation",
                "dependency_compat: source-obs-2",
                "summary-obs-2",
                "warning",
                Some("revision-obs-2"),
                "2026-12-15T00:00:02Z"
            ),
            item(
                "r-enabled:rev-1",
                "routine",
                "Approval needed: Enabled routine",
                "Routine paused before mutating step at revision rev-1 (hop 1).",
                "warning",
                Some("r-enabled"),
                "2026-12-16T00:00:11Z"
            ),
            item(
                "r-missing:rev-2",
                "routine",
                "Approval needed: r-missing",
                "Routine paused before mutating step at revision rev-2 (hop 0).",
                "warning",
                Some("r-missing"),
                "2026-12-16T00:00:12Z"
            ),
        ]
    );
    assert_eq!(
        briefing.discovered_regressions,
        vec![
            item(
                "obs-1",
                "observation",
                "ci_failure: source-obs-1",
                "summary-obs-1",
                "critical",
                Some("revision-obs-1"),
                "2026-12-15T00:00:01Z"
            ),
            item(
                "f-at-risk",
                "feature_health",
                "Feature billing",
                "Feature `billing` is at_risk (repair attempts: 2).",
                "warning",
                None,
                "2026-12-16T00:00:09Z"
            ),
            item(
                "f-invalidated",
                "feature_health",
                "Feature auth",
                "Feature `auth` is invalidated (repair attempts: 1).",
                "critical",
                Some("artifact://three"),
                "2026-12-16T00:00:10Z"
            ),
        ]
    );
    // Verified outcomes keep source order: decisions, completed checkpoints, resolved observations,
    // verified/restored features.
    assert_eq!(
        briefing.verified_outcomes,
        vec![
            item(
                "d-revalidated",
                "decision",
                "D3",
                "rule-d3",
                "info",
                Some("d-revalidated-v1"),
                "2026-12-16T00:00:01Z"
            ),
            item(
                "cp-done",
                "checkpoint",
                "Ship export",
                "Completed 2 step(s).",
                "info",
                Some("run-cp-done"),
                "2026-12-16T00:00:04Z"
            ),
            item(
                "obs-4",
                "observation",
                "Resolved flaky_test: source-obs-4",
                "summary-obs-4",
                "info",
                Some("revision-obs-4"),
                "2026-12-16T00:00:06Z"
            ),
            item(
                "obs-5",
                "observation",
                "Resolved perf_regression: source-obs-5",
                "summary-obs-5",
                "info",
                Some("revision-obs-5"),
                "2026-12-15T00:00:05Z"
            ),
            item(
                "f-verified",
                "feature_health",
                "Feature checkout",
                "Verified feature `checkout` at revision rev-2.",
                "info",
                Some("rev-2"),
                "2026-12-16T00:00:07Z"
            ),
        ]
    );
    assert_eq!(
        briefing.recommended_next_actions,
        vec![
            "Enabled routine · run visual check at rev-3",
            "Investigate 3 discovered regression(s) or at-risk feature(s).",
            "Reconcile 2 paused worker checkpoint(s).",
            "Resolve 3 blocker(s) or pending routine approval(s).",
            "Review 2 challenged or contradicted decision(s).",
        ]
    );
    assert_eq!(briefing.routines.len(), 2);
    assert_eq!(briefing.routines[0].id, "r-enabled");
    assert_eq!(briefing.routines[1].id, "r-disabled");
}

#[test]
fn an_empty_snapshot_produces_empty_buckets_actions_and_routines() {
    let briefing = aggregate(BriefingSnapshot {
        project_id: "empty".into(),
        decisions: vec![],
        checkpoints: vec![],
        observations: vec![],
        features: vec![],
        routines: vec![],
        paused_receipts: vec![],
        dispatched_receipts: vec![],
        maintenance_jobs: vec![],
        generated_at: "2026-12-17T00:00:00Z".into(),
    });
    assert_eq!(briefing.project_id, "empty");
    assert_eq!(briefing.generated_at, "2026-12-17T00:00:00Z");
    assert!(briefing.verified_outcomes.is_empty());
    assert!(briefing.unresolved_blockers.is_empty());
    assert!(briefing.decisions_needing_attention.is_empty());
    assert!(briefing.discovered_regressions.is_empty());
    assert!(briefing.paused_checkpoints.is_empty());
    assert!(briefing.recommended_next_actions.is_empty());
    assert!(briefing.routines.is_empty());
}
