//! The expected Return Briefing wire value, built from seeded domain records and the documented
//! bucket rules (never from the briefing implementation).

use std::collections::BTreeSet;

use orbyn_contracts::{
    AlwaysOnObservationKind, BriefingItem, CheckpointStatus, CrewReturnBriefing,
    DecisionLifecycleState, FeatureHealthState, RoutineReceiptStatus,
};

use crate::app::Core;

fn item(
    id: &str,
    source: &str,
    title: String,
    summary: String,
    severity: &str,
    reference_id: Option<String>,
    updated_at: &str,
) -> BriefingItem {
    BriefingItem {
        id: id.to_owned(),
        source: source.to_owned(),
        title,
        summary,
        severity: severity.to_owned(),
        reference_id,
        updated_at: updated_at.to_owned(),
    }
}

/// Builds the expected wire value from the stored domain records and documented rules.
pub(super) fn expected_briefing(core: &Core, project_id: &str) -> CrewReturnBriefing {
    let decisions = core.crew_decisions_project(project_id).unwrap().decisions;
    let checkpoints = core.store.list_crew_worker_checkpoints(project_id).unwrap();
    let observations = core.store.list_always_on_observations(project_id).unwrap();
    let features = core.store.list_crew_feature_health(project_id).unwrap();
    let routines = core.store.list_crew_routine_chains(project_id).unwrap();
    let paused_receipts = core
        .store
        .list_crew_routine_receipts_by_status(project_id, RoutineReceiptStatus::PausedForApproval)
        .unwrap();
    let dispatched_receipts = core
        .store
        .list_crew_routine_receipts_by_status(project_id, RoutineReceiptStatus::Dispatched)
        .unwrap();

    let mut verified_outcomes = Vec::new();
    let mut unresolved_blockers = Vec::new();
    let mut decisions_needing_attention = Vec::new();
    let mut discovered_regressions = Vec::new();
    let mut paused_checkpoints = Vec::new();
    let mut next_actions = BTreeSet::new();

    for decision in &decisions {
        let Some(version) = decision.current_version.as_ref() else {
            continue;
        };
        match version.lifecycle_state {
            DecisionLifecycleState::Challenged | DecisionLifecycleState::Contradicted => {
                let severity = if version.lifecycle_state == DecisionLifecycleState::Contradicted {
                    "critical"
                } else {
                    "warning"
                };
                decisions_needing_attention.push(item(
                    &decision.id,
                    "decision",
                    decision.title.clone(),
                    version.rule_summary.clone(),
                    severity,
                    Some(version.id.clone()),
                    &decision.updated_at,
                ));
            }
            DecisionLifecycleState::Revalidated => verified_outcomes.push(item(
                &decision.id,
                "decision",
                decision.title.clone(),
                version.rule_summary.clone(),
                "info",
                Some(version.id.clone()),
                &decision.updated_at,
            )),
            _ => {}
        }
    }

    for cp in &checkpoints {
        match cp.status {
            CheckpointStatus::PausedForOwner => {
                let reason = cp
                    .interruption_reason
                    .clone()
                    .unwrap_or_else(|| "Paused for owner reconciliation.".into());
                paused_checkpoints.push(item(
                    &cp.id,
                    "checkpoint",
                    cp.objective.clone(),
                    reason,
                    "warning",
                    Some(cp.run_id.clone()),
                    &cp.updated_at,
                ));
            }
            CheckpointStatus::Completed => verified_outcomes.push(item(
                &cp.id,
                "checkpoint",
                cp.objective.clone(),
                format!("Completed {} step(s).", cp.completed_steps.len()),
                "info",
                Some(cp.run_id.clone()),
                &cp.updated_at,
            )),
            _ => {}
        }
    }

    for obs in &observations {
        match obs.status {
            orbyn_contracts::AlwaysOnObservationStatus::Open => {
                let is_regression = matches!(
                    obs.kind,
                    AlwaysOnObservationKind::CiFailure
                        | AlwaysOnObservationKind::DesignDrift
                        | AlwaysOnObservationKind::PerfRegression
                        | AlwaysOnObservationKind::FlakyTest
                );
                let entry = item(
                    &obs.id,
                    "observation",
                    format!("{}: {}", obs.kind.as_str(), obs.source_key),
                    obs.summary.clone(),
                    if is_regression { "critical" } else { "warning" },
                    Some(obs.revision.clone()),
                    &obs.last_seen_at,
                );
                if is_regression {
                    discovered_regressions.push(entry);
                } else {
                    unresolved_blockers.push(entry);
                }
            }
            orbyn_contracts::AlwaysOnObservationStatus::Resolved => verified_outcomes.push(item(
                &obs.id,
                "observation",
                format!("Resolved {}: {}", obs.kind.as_str(), obs.source_key),
                obs.summary.clone(),
                "info",
                Some(obs.revision.clone()),
                obs.resolved_at.as_deref().unwrap_or(&obs.last_seen_at),
            )),
            _ => {}
        }
    }

    for feature in &features {
        match feature.health_state {
            FeatureHealthState::Verified | FeatureHealthState::Restored => {
                let verb = if feature.health_state == FeatureHealthState::Restored {
                    "Restored"
                } else {
                    "Verified"
                };
                verified_outcomes.push(item(
                    &feature.id,
                    "feature_health",
                    feature.title.clone(),
                    format!(
                        "{verb} feature `{}` at revision {}.",
                        feature.feature_key,
                        feature.verified_revision.as_deref().unwrap_or("unknown")
                    ),
                    "info",
                    feature.verified_revision.clone(),
                    &feature.updated_at,
                ));
            }
            FeatureHealthState::AtRisk | FeatureHealthState::Invalidated => {
                let severity = if feature.health_state == FeatureHealthState::Invalidated {
                    "critical"
                } else {
                    "warning"
                };
                discovered_regressions.push(item(
                    &feature.id,
                    "feature_health",
                    feature.title.clone(),
                    format!(
                        "Feature `{}` is {} (repair attempts: {}).",
                        feature.feature_key,
                        feature.health_state.as_str(),
                        feature.repair_attempts_for_rev
                    ),
                    severity,
                    feature.evidence_uri.clone(),
                    &feature.updated_at,
                ));
            }
        }
    }

    for receipt in &paused_receipts {
        let routine_name = routines
            .iter()
            .find(|routine| routine.id == receipt.routine_id)
            .map(|routine| routine.name.clone())
            .unwrap_or_else(|| receipt.routine_id.clone());
        unresolved_blockers.push(item(
            &format!("{}:{}", receipt.routine_id, receipt.source_revision),
            "routine",
            format!("Approval needed: {routine_name}"),
            format!(
                "Routine paused before mutating step at revision {} (hop {}).",
                receipt.source_revision, receipt.hop_count
            ),
            "warning",
            Some(receipt.routine_id.clone()),
            &receipt.recorded_at,
        ));
    }
    for receipt in &dispatched_receipts {
        if let Some(routine) = routines
            .iter()
            .find(|routine| routine.enabled && routine.id == receipt.routine_id)
        {
            next_actions.insert(format!(
                "{} · {} at {}",
                routine.name,
                routine.action_kind.as_str().replace('_', " "),
                receipt.source_revision
            ));
        }
    }
    if !decisions_needing_attention.is_empty() {
        next_actions.insert(format!(
            "Review {} challenged or contradicted decision(s).",
            decisions_needing_attention.len()
        ));
    }
    if !paused_checkpoints.is_empty() {
        next_actions.insert(format!(
            "Reconcile {} paused worker checkpoint(s).",
            paused_checkpoints.len()
        ));
    }
    if !discovered_regressions.is_empty() {
        next_actions.insert(format!(
            "Investigate {} discovered regression(s) or at-risk feature(s).",
            discovered_regressions.len()
        ));
    }
    if !unresolved_blockers.is_empty() {
        next_actions.insert(format!(
            "Resolve {} blocker(s) or pending routine approval(s).",
            unresolved_blockers.len()
        ));
    }

    // The single wall-clock field is filled by the comparison; every other field is frozen.
    CrewReturnBriefing {
        project_id: project_id.to_owned(),
        verified_outcomes,
        unresolved_blockers,
        decisions_needing_attention,
        discovered_regressions,
        paused_checkpoints,
        recommended_next_actions: next_actions.into_iter().collect(),
        routines,
        paused_routine_receipts: Some(paused_receipts),
        generated_at: String::new(),
    }
}
