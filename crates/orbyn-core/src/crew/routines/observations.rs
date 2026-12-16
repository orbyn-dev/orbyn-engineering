//! Deliver a bounded, approval-aware sequence of proposals to the return briefing.
//! A dispatch receipt never means the requested check ran or grants permission.
use orbyn_contracts::{
    AlwaysOnObservation, AlwaysOnObservationKind, AlwaysOnObservationStatus, RoutineTriggerKind,
    RoutineTriggerOutcome,
};

use super::MAX_CHAIN_HOPS;
use crate::app::Core;
use crate::error::Result;
use crate::util::unix_now;

impl Core {
    pub(in crate::crew) fn route_observation(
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
            let mut current = entry;
            for hop in 0..MAX_CHAIN_HOPS {
                if self.trigger_routine_chain(project, &current.id, revision, hop, hour, false)?
                    != RoutineTriggerOutcome::Dispatched
                {
                    break;
                }
                let Some(next) = routines
                    .iter()
                    .find(|r| current.next_routine_id.as_ref() == Some(&r.id))
                else {
                    break;
                };
                current = next;
            }
        }
        Ok(())
    }
}
