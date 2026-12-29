//! The Return Briefing read model: one bounded snapshot of the six durable record groups,
//! and the pure aggregation that turns it into the wire contract.
//!
//! Loading and aggregation are separate on purpose: `kernel::load_snapshot` (and the legacy
//! host fallback) make the bounded store reads and take the single host timestamp; `aggregate`
//! turns the resulting snapshot into the wire value and takes no clock, database or environment
//! of its own.

use std::collections::{BTreeSet, HashSet};

use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind, AlwaysOnObservationStatus, AutonomousJobStatus,
    AutonomousMaintenanceJob, AutonomousWorkflow, BriefingItem, CheckpointStatus, CrewDecision,
    CrewFeatureHealth, CrewReturnBriefing, CrewRoutineChain, CrewRoutineReceipt,
    CrewWorkerCheckpoint, DecisionLifecycleState, FeatureHealthState,
};

/// Every record group the Return Briefing reads in one pass, with one host timestamp.
///
/// The groups carry the records exactly as their owning store reads return them. Their order is
/// the store's order and the aggregation preserves it; `generated_at` is the single wall-clock
/// read for the response. Each group uses the store's own scoped read and connection, exactly as
/// the original method does: this is one read order and one timestamp, not a transactional
/// SQLite snapshot.
pub(crate) struct BriefingSnapshot {
    pub(crate) project_id: String,
    pub(crate) decisions: Vec<CrewDecision>,
    pub(crate) checkpoints: Vec<CrewWorkerCheckpoint>,
    pub(crate) observations: Vec<AlwaysOnObservation>,
    pub(crate) features: Vec<CrewFeatureHealth>,
    pub(crate) routines: Vec<CrewRoutineChain>,
    pub(crate) paused_receipts: Vec<CrewRoutineReceipt>,
    pub(crate) dispatched_receipts: Vec<CrewRoutineReceipt>,
    pub(crate) maintenance_jobs: Vec<AutonomousMaintenanceJob>,
    pub(crate) generated_at: String,
}

fn push_unique(
    list: &mut Vec<BriefingItem>,
    seen: &mut HashSet<(String, String)>,
    item: BriefingItem,
) {
    if seen.insert((item.source.clone(), item.id.clone())) {
        list.push(item);
    }
}

fn workflow_label(workflow: AutonomousWorkflow) -> &'static str {
    match workflow {
        AutonomousWorkflow::Counterexamples => "Counterexamples",
        AutonomousWorkflow::BugImmunity => "Bug Immunity",
        AutonomousWorkflow::FutureStateSimulator => "Future-State Simulator",
        AutonomousWorkflow::IntentDebugger => "Intent Debugger",
        AutonomousWorkflow::ComplexityReduction => "Complexity Reduction",
        AutonomousWorkflow::TimeMachine => "Time Machine",
    }
}

/// Deterministic, LLM-free aggregation of the snapshot into the Return Briefing wire value.
///
/// The only inputs are the snapshot; the only clock value is `snapshot.generated_at`.
pub(crate) fn aggregate(snapshot: BriefingSnapshot) -> CrewReturnBriefing {
    let BriefingSnapshot {
        project_id,
        decisions,
        checkpoints,
        observations,
        features,
        routines,
        paused_receipts,
        dispatched_receipts,
        maintenance_jobs,
        generated_at,
    } = snapshot;

    let mut verified_outcomes = Vec::new();
    let mut unresolved_blockers = Vec::new();
    let mut decisions_needing_attention = Vec::new();
    let mut discovered_regressions = Vec::new();
    let mut paused_checkpoints = Vec::new();
    let mut next_actions = BTreeSet::new();
    let paused_routine_receipts = paused_receipts.clone();

    let mut seen_verified = HashSet::new();
    let mut seen_blockers = HashSet::new();
    let mut seen_decisions = HashSet::new();
    let mut seen_regressions = HashSet::new();
    let mut seen_checkpoints = HashSet::new();

    // 1. Living Engineering Memory (crew_decisions)
    for decision in decisions {
        if decision.deleted_at.is_some() {
            continue;
        }
        let Some(ver) = decision.current_version else {
            continue;
        };
        match ver.lifecycle_state {
            DecisionLifecycleState::Challenged | DecisionLifecycleState::Contradicted => {
                let severity = if ver.lifecycle_state == DecisionLifecycleState::Contradicted {
                    "critical"
                } else {
                    "warning"
                };
                push_unique(
                    &mut decisions_needing_attention,
                    &mut seen_decisions,
                    BriefingItem {
                        id: decision.id.clone(),
                        source: "decision".into(),
                        title: decision.title,
                        summary: ver.rule_summary,
                        severity: severity.into(),
                        reference_id: Some(ver.id),
                        updated_at: decision.updated_at,
                    },
                );
            }
            DecisionLifecycleState::Revalidated => {
                push_unique(
                    &mut verified_outcomes,
                    &mut seen_verified,
                    BriefingItem {
                        id: decision.id.clone(),
                        source: "decision".into(),
                        title: decision.title,
                        summary: ver.rule_summary,
                        severity: "info".into(),
                        reference_id: Some(ver.id),
                        updated_at: decision.updated_at,
                    },
                );
            }
            _ => {}
        }
    }

    // 2. Crew Continuity (crew_worker_checkpoints)
    for cp in checkpoints {
        match cp.status {
            CheckpointStatus::PausedForOwner => {
                let reason = cp
                    .interruption_reason
                    .unwrap_or_else(|| "Paused for owner reconciliation.".into());
                push_unique(
                    &mut paused_checkpoints,
                    &mut seen_checkpoints,
                    BriefingItem {
                        id: cp.id.clone(),
                        source: "checkpoint".into(),
                        title: cp.objective,
                        summary: reason,
                        severity: "warning".into(),
                        reference_id: Some(cp.run_id),
                        updated_at: cp.updated_at,
                    },
                );
            }
            CheckpointStatus::Completed => {
                push_unique(
                    &mut verified_outcomes,
                    &mut seen_verified,
                    BriefingItem {
                        id: cp.id.clone(),
                        source: "checkpoint".into(),
                        title: cp.objective,
                        summary: format!("Completed {} step(s).", cp.completed_steps.len()),
                        severity: "info".into(),
                        reference_id: Some(cp.run_id),
                        updated_at: cp.updated_at,
                    },
                );
            }
            _ => {}
        }
    }

    // 3. Always-On Observations (crew_always_on_observations)
    for obs in observations {
        match obs.status {
            AlwaysOnObservationStatus::Open => {
                let is_regression = matches!(
                    obs.kind,
                    AlwaysOnObservationKind::CiFailure
                        | AlwaysOnObservationKind::DesignDrift
                        | AlwaysOnObservationKind::PerfRegression
                        | AlwaysOnObservationKind::FlakyTest
                );
                let item = BriefingItem {
                    id: obs.id.clone(),
                    source: "observation".into(),
                    title: format!("{}: {}", obs.kind.as_str(), obs.source_key),
                    summary: obs.summary,
                    severity: if is_regression { "critical" } else { "warning" }.into(),
                    reference_id: Some(obs.revision),
                    updated_at: obs.last_seen_at,
                };
                if is_regression {
                    push_unique(&mut discovered_regressions, &mut seen_regressions, item);
                } else {
                    push_unique(&mut unresolved_blockers, &mut seen_blockers, item);
                }
            }
            AlwaysOnObservationStatus::Resolved => {
                push_unique(
                    &mut verified_outcomes,
                    &mut seen_verified,
                    BriefingItem {
                        id: obs.id.clone(),
                        source: "observation".into(),
                        title: format!("Resolved {}: {}", obs.kind.as_str(), obs.source_key),
                        summary: obs.summary,
                        severity: "info".into(),
                        reference_id: Some(obs.revision),
                        updated_at: obs.resolved_at.unwrap_or(obs.last_seen_at),
                    },
                );
            }
            _ => {}
        }
    }

    // 4. Autonomous Engineering Maintenance (crew_feature_health)
    for feature in features {
        match feature.health_state {
            FeatureHealthState::Verified | FeatureHealthState::Restored => {
                let verb = if feature.health_state == FeatureHealthState::Restored {
                    "Restored"
                } else {
                    "Verified"
                };
                push_unique(
                    &mut verified_outcomes,
                    &mut seen_verified,
                    BriefingItem {
                        id: feature.id.clone(),
                        source: "feature_health".into(),
                        title: feature.title,
                        summary: format!(
                            "{verb} feature `{}` at revision {}.",
                            feature.feature_key,
                            feature.verified_revision.as_deref().unwrap_or("unknown")
                        ),
                        severity: "info".into(),
                        reference_id: feature.verified_revision,
                        updated_at: feature.updated_at,
                    },
                );
            }
            FeatureHealthState::AtRisk | FeatureHealthState::Invalidated => {
                let severity = if feature.health_state == FeatureHealthState::Invalidated {
                    "critical"
                } else {
                    "warning"
                };
                push_unique(
                    &mut discovered_regressions,
                    &mut seen_regressions,
                    BriefingItem {
                        id: feature.id.clone(),
                        source: "feature_health".into(),
                        title: feature.title,
                        summary: format!(
                            "Feature `{}` is {} (repair attempts: {}).",
                            feature.feature_key,
                            feature.health_state.as_str(),
                            feature.repair_attempts_for_rev
                        ),
                        severity: severity.into(),
                        reference_id: feature.evidence_uri,
                        updated_at: feature.updated_at,
                    },
                );
            }
        }
    }

    // 5. Paused Conditional Routine Receipts (crew_routine_receipts)
    for receipt in paused_receipts {
        let routine_name = routines
            .iter()
            .find(|r| r.id == receipt.routine_id)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| receipt.routine_id.clone());
        push_unique(
            &mut unresolved_blockers,
            &mut seen_blockers,
            BriefingItem {
                id: format!("{}:{}", receipt.routine_id, receipt.source_revision),
                source: "routine".into(),
                title: format!("Approval needed: {routine_name}"),
                summary: format!(
                    "Routine paused before mutating step at revision {} (hop {}).",
                    receipt.source_revision, receipt.hop_count
                ),
                severity: "warning".into(),
                reference_id: Some(receipt.routine_id),
                updated_at: receipt.recorded_at,
            },
        );
    }

    // Dispatched work is a proposal, never a claim that an action completed.
    for receipt in dispatched_receipts {
        if let Some(routine) = routines
            .iter()
            .find(|r| r.enabled && r.id == receipt.routine_id)
        {
            next_actions.insert(format!(
                "{} · {} at {}",
                routine.name,
                routine.action_kind.as_str().replace('_', " "),
                receipt.source_revision
            ));
        }
    }

    // 6. Autonomous Maintenance Jobs (crew_maintenance_jobs)
    for job in maintenance_jobs {
        let title = format!(
            "Autonomous {} ({})",
            workflow_label(job.workflow),
            job.trigger_origin
        );
        let ref_id = Some(job.source_revision.clone());
        match job.status {
            // Keep provisional_only and `prov-exec:*` spend-ledger rows out of verified outcomes.
            AutonomousJobStatus::Completed
                if !job.provisional_only && !job.job_key.starts_with("prov-exec:") =>
            {
                push_unique(
                    &mut verified_outcomes,
                    &mut seen_verified,
                    BriefingItem {
                        id: job.job_key.clone(),
                        source: "autonomous_maintenance".into(),
                        title,
                        summary: job.summary.clone(),
                        severity: "info".into(),
                        reference_id: ref_id,
                        updated_at: job.updated_at.clone(),
                    },
                );
            }
            AutonomousJobStatus::Escalated | AutonomousJobStatus::PausedUncertainEffect => {
                let severity = if job.status == AutonomousJobStatus::Escalated {
                    "critical"
                } else {
                    "warning"
                };
                let summary = job
                    .escalation_reason
                    .clone()
                    .unwrap_or_else(|| job.summary.clone());
                let item = BriefingItem {
                    id: job.job_key.clone(),
                    source: "autonomous_maintenance".into(),
                    title,
                    summary,
                    severity: severity.into(),
                    reference_id: ref_id,
                    updated_at: job.updated_at.clone(),
                };
                push_unique(
                    &mut decisions_needing_attention,
                    &mut seen_decisions,
                    item.clone(),
                );
                push_unique(&mut unresolved_blockers, &mut seen_blockers, item);
            }
            AutonomousJobStatus::Blocked => {
                let summary = job
                    .escalation_reason
                    .clone()
                    .unwrap_or_else(|| job.summary.clone());
                push_unique(
                    &mut unresolved_blockers,
                    &mut seen_blockers,
                    BriefingItem {
                        id: job.job_key.clone(),
                        source: "autonomous_maintenance".into(),
                        title,
                        summary,
                        severity: "warning".into(),
                        reference_id: ref_id,
                        updated_at: job.updated_at.clone(),
                    },
                );
            }
            AutonomousJobStatus::Completed
            | AutonomousJobStatus::Queued
            | AutonomousJobStatus::Running
            | AutonomousJobStatus::Deferred
            | AutonomousJobStatus::Cancelled => {}
        }
    }

    // 7. Deterministic recommended next actions (0 LLM calls)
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

    CrewReturnBriefing {
        project_id,
        verified_outcomes,
        unresolved_blockers,
        decisions_needing_attention,
        discovered_regressions,
        paused_checkpoints,
        recommended_next_actions: next_actions.into_iter().collect(),
        routines,
        paused_routine_receipts: Some(paused_routine_receipts),
        generated_at,
    }
}
