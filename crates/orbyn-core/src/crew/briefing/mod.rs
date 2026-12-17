//! Crew Return Briefing (Phase 6).
//! Pure SQLite aggregation with **0 LLM calls**: summarizes verified outcomes,
//! unresolved blockers, decisions needing attention, discovered regressions,
//! paused checkpoints, and recommended next actions from durable local state.
//!
//! `kernel` registers the snapshot-provider service and the typed `crew.briefing.read.v1` query;
//! `read` holds the pure snapshot/aggregation; the original end-to-end implementation below stays
//! intact as the independent fallback (the compiled default selects the registered query;
//! `ORBYN_KERNEL_READS=legacy` restores the original path).

use std::collections::{BTreeSet, HashSet};

use orbyn_contracts::{
    AlwaysOnObservationKind, AlwaysOnObservationStatus, BriefingItem, CheckpointStatus,
    CrewReturnBriefing, DecisionLifecycleState, FeatureHealthState, RoutineReceiptStatus,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{KernelError, RequestScope};
use crate::util::now;

pub(crate) mod kernel;
pub(crate) mod read;

#[cfg(test)]
mod tests;

fn push_unique(
    list: &mut Vec<BriefingItem>,
    seen: &mut HashSet<(String, String)>,
    item: BriefingItem,
) {
    if seen.insert((item.source.clone(), item.id.clone())) {
        list.push(item);
    }
}

impl Core {
    /// Returns the deterministic, LLM-free Return Briefing for a trusted project.
    ///
    /// When the trusted local pilot selection names `crew.briefing.read.v1`, the read runs through
    /// the registered Kernel query; otherwise, and whenever that registered path is unavailable or
    /// fails internally, the untouched original end-to-end method serves it. Authorization and
    /// domain refusals from the registered path are returned unchanged and never retried through
    /// the original path.
    pub fn crew_return_briefing(&self, project_id: &str) -> Result<CrewReturnBriefing> {
        if !self.kernel_read_selected(kernel::QUERY_KEY) {
            return self.crew_return_briefing_original(project_id);
        }
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let reader = kernel::BriefingReader::for_project(self.store.clone(), project_id.to_owned());
        let scope = RequestScope::project(project_id)?;
        let input = kernel::BriefingInput {
            generated_at: now(),
        };
        match self
            .kernel
            .invoke::<kernel::BriefingQuery>(&scope, &reader, input)
        {
            Ok(briefing) => Ok(briefing),
            Err(KernelError::Refused(error)) => Err(error),
            Err(error) => {
                debug_assert!(error.may_fall_back());
                // Warn once per process so a sticky failure is visible without flooding logs; shutdown
                // cancellations also land here and repeat on every request until the process exits.
                static FALLBACK_WARNED: std::sync::Once = std::sync::Once::new();
                FALLBACK_WARNED.call_once(|| {
                    tracing::warn!(
                        plugin = error.plugin(),
                        "the registered briefing read is unavailable; falling back to the original implementation (later fallbacks are not logged)"
                    );
                });
                self.crew_return_briefing_original(project_id)
            }
        }
    }

    /// The original end-to-end Return Briefing implementation, kept as the independent fallback
    /// during the Kernel migration. It keeps its own gates, store read order and aggregation.
    pub(crate) fn crew_return_briefing_original(
        &self,
        project_id: &str,
    ) -> Result<CrewReturnBriefing> {
        self.crew_preview_only()?;
        let owner = self.store.project(project_id)?;
        if !owner.trusted {
            return Err(CoreError::FolderUntrusted);
        }

        let decisions = self.store.list_decisions(project_id)?;
        let checkpoints = self.store.list_crew_worker_checkpoints(project_id)?;
        let observations = self.store.list_always_on_observations(project_id)?;
        let features = self.store.list_crew_feature_health(project_id)?;
        let routines = self.store.list_crew_routine_chains(project_id)?;
        let paused_receipts = self.store.list_crew_routine_receipts_by_status(
            project_id,
            RoutineReceiptStatus::PausedForApproval,
        )?;

        let mut verified_outcomes = Vec::new();
        let mut unresolved_blockers = Vec::new();
        let mut decisions_needing_attention = Vec::new();
        let mut discovered_regressions = Vec::new();
        let mut paused_checkpoints = Vec::new();
        let mut next_actions = BTreeSet::new();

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
        for receipt in self
            .store
            .list_crew_routine_receipts_by_status(project_id, RoutineReceiptStatus::Dispatched)?
        {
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

        // 6. Deterministic recommended next actions (0 LLM calls)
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

        Ok(CrewReturnBriefing {
            project_id: project_id.to_owned(),
            verified_outcomes,
            unresolved_blockers,
            decisions_needing_attention,
            discovered_regressions,
            paused_checkpoints,
            recommended_next_actions: next_actions.into_iter().collect(),
            routines,
            generated_at: now(),
        })
    }
}
