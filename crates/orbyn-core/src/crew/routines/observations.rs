//! Dispatch bounded, approval-aware routine chains and execute their deterministic action.
//! No dispatch bypasses approval or quiet hours, and no action calls a model.
use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind, AlwaysOnObservationStatus, CrewRoutineChain,
    DecisionLifecycleState, FeatureHealthState, RoutineActionKind, RoutineReceiptStatus,
    RoutineTriggerKind, RoutineTriggerOutcome,
};
use serde_json::json;

use super::MAX_CHAIN_HOPS;
use crate::app::Core;
use crate::error::Result;
use crate::util::{now, unix_now};

impl Core {
    pub(crate) fn route_observation(
        &self,
        event: &AlwaysOnObservation,
        paths: &[String],
    ) -> Result<()> {
        if event.status != AlwaysOnObservationStatus::Open {
            return Ok(());
        }
        let project = &event.project_id;
        let frames = if event.kind == AlwaysOnObservationKind::DesignDrift {
            std::slice::from_ref(&event.source_key)
        } else {
            &[]
        };
        self.mark_features_at_risk_for_change(
            project,
            paths,
            frames,
            &event.affected_decision_ids,
        )?;
        self.hook_observation_routed(event);
        let trigger = match event.kind {
            AlwaysOnObservationKind::CiFailure => RoutineTriggerKind::CiFailure,
            AlwaysOnObservationKind::DesignDrift => RoutineTriggerKind::DesignChange,
            AlwaysOnObservationKind::DependencyCompat => RoutineTriggerKind::DependencyUpdate,
            _ => return Ok(()),
        };
        self.route_routines(project, trigger, &event.revision)
    }

    pub(in crate::crew) fn route_routines(
        &self,
        project: &str,
        trigger: RoutineTriggerKind,
        revision: &str,
    ) -> Result<()> {
        let routines = self.list_crew_routine_chains(project)?;
        let hour = (unix_now().rem_euclid(86400) / 3600) as u8;
        for entry in &routines {
            // A descendant must never bypass an upstream approval or quiet-hours pause.
            if entry.trigger_kind != trigger
                || routines
                    .iter()
                    .any(|r| r.next_routine_id.as_ref() == Some(&entry.id))
            {
                continue;
            }
            self.dispatch_routine_chain_from(project, &routines, &entry.id, revision, 0, hour)?;
        }
        Ok(())
    }

    pub(super) fn dispatch_routine_chain_from(
        &self,
        project: &str,
        routines: &[CrewRoutineChain],
        start_id: &str,
        revision: &str,
        start_hop: u32,
        hour: u8,
    ) -> Result<()> {
        let mut current_id = Some(start_id);
        for hop in start_hop..MAX_CHAIN_HOPS {
            let Some(current) = current_id.and_then(|id| routines.iter().find(|r| r.id == id))
            else {
                break;
            };
            if self.trigger_routine_chain(project, &current.id, revision, hop, hour, false)?
                != RoutineTriggerOutcome::Dispatched
            {
                break;
            }
            let ts = now();
            let status = match self.execute_routine_action(project, current, revision, hop, "crew")
            {
                Ok(status) => status,
                Err(error) => {
                    let _ = self.store.complete_crew_routine_receipt(
                        project,
                        &current.id,
                        revision,
                        RoutineReceiptStatus::Failed,
                        "crew",
                        &ts,
                    );
                    return Err(error);
                }
            };
            self.store.complete_crew_routine_receipt(
                project,
                &current.id,
                revision,
                status,
                "crew",
                &ts,
            )?;
            if status != RoutineReceiptStatus::Completed {
                break;
            }
            current_id = current.next_routine_id.as_deref();
        }
        Ok(())
    }

    /// Executes one deterministic routine action against durable Core state. Mutating actions
    /// already passed the approval gate before reaching here.
    pub(super) fn execute_routine_action(
        &self,
        project: &str,
        routine: &CrewRoutineChain,
        revision: &str,
        hop: u32,
        actor: &str,
    ) -> Result<RoutineReceiptStatus> {
        let (status, detail) = match routine.action_kind {
            RoutineActionKind::CompareDesignDrift => {
                let drift_frames: Vec<String> = self
                    .store
                    .list_always_on_observations(project)?
                    .into_iter()
                    .filter(|o| {
                        o.status == AlwaysOnObservationStatus::Open
                            && o.kind == AlwaysOnObservationKind::DesignDrift
                    })
                    .map(|o| o.source_key)
                    .collect();
                let challenged = self.challenged_decision_ids(project)?;
                let affected = self.mark_features_at_risk_for_change(
                    project,
                    &[],
                    &drift_frames,
                    &challenged,
                )?;
                (
                    RoutineReceiptStatus::Completed,
                    json!({
                        "outcome": "completed",
                        "affectedFeatures": affected.len(),
                        "challengedDecisions": challenged.len(),
                    }),
                )
            }
            RoutineActionKind::RunVisualCheck => {
                let bound_frames = self
                    .store
                    .list_crew_feature_health(project)?
                    .into_iter()
                    .filter(|feature| !feature.bound_design_frames.is_empty())
                    .count();
                (
                    RoutineReceiptStatus::Failed,
                    json!({
                        "outcome": "skipped",
                        "reason": "Visual check runner is unavailable to synchronous routine execution; no browser check ran.",
                        "boundFrameFeatures": bound_frames,
                    }),
                )
            }
            RoutineActionKind::RevalidateFeature | RoutineActionKind::PrepareCorrection => {
                let only_initial = routine.action_kind == RoutineActionKind::RevalidateFeature;
                let (mut checked, mut proposals) = (0usize, 0usize);
                for feature in self.store.list_crew_feature_health(project)? {
                    if !feature.watcher_enabled
                        || !matches!(
                            feature.health_state,
                            FeatureHealthState::AtRisk | FeatureHealthState::Invalidated
                        )
                    {
                        continue;
                    }
                    checked += 1;
                    if (!only_initial || feature.repair_attempts_for_rev == 0)
                        && self
                            .request_bounded_repair(project, &feature.id, revision)?
                            .allowed
                    {
                        proposals += 1;
                    }
                }
                (
                    RoutineReceiptStatus::Completed,
                    json!({
                        "outcome": "completed",
                        "checkedFeatures": checked,
                        "proposalsAuthorized": proposals,
                    }),
                )
            }
            RoutineActionKind::IndependentReview => {
                let features = self.store.list_crew_feature_health(project)?;
                let at_risk = features
                    .iter()
                    .filter(|f| {
                        matches!(
                            f.health_state,
                            FeatureHealthState::AtRisk | FeatureHealthState::Invalidated
                        )
                    })
                    .count();
                let open_proposals = self
                    .store
                    .open_crew_feature_repair_proposals(Some(project))?
                    .len();
                (
                    RoutineReceiptStatus::Failed,
                    json!({
                        "outcome": "skipped",
                        "reason": "Independent review needs a Reviewer run or task; routine actions do not launch workers and no review ran.",
                        "atRiskFeatures": at_risk,
                        "openProposals": open_proposals,
                        "challengedDecisions": self.challenged_decision_ids(project)?.len(),
                    }),
                )
            }
            RoutineActionKind::PrepareLinkedPr => {
                let is_git = self.store.project(project)?.is_git;
                let open_proposals = self
                    .store
                    .open_crew_feature_repair_proposals(Some(project))?
                    .len();
                (
                    RoutineReceiptStatus::Failed,
                    json!({
                        "outcome": "skipped",
                        "reason": "No prepared correction branch is available; no linked pull request was created.",
                        "isGit": is_git,
                        "openProposals": open_proposals,
                    }),
                )
            }
        };
        self.store.record_crew_routine_execution_audit(
            crate::store::crew_routines::RoutineExecutionAudit {
                project_id: project,
                routine_id: &routine.id,
                source_revision: revision,
                action_kind: routine.action_kind,
                hop_count: hop,
                detail,
            },
            actor,
        )?;
        Ok(status)
    }

    fn challenged_decision_ids(&self, project: &str) -> Result<Vec<String>> {
        Ok(self
            .store
            .list_decisions(project)?
            .into_iter()
            .filter(|decision| {
                decision.deleted_at.is_none()
                    && decision.current_version.as_ref().is_some_and(|version| {
                        matches!(
                            version.lifecycle_state,
                            DecisionLifecycleState::Challenged
                                | DecisionLifecycleState::Contradicted
                        )
                    })
            })
            .map(|decision| decision.id)
            .collect())
    }
}
