//! Persist person-owned decision evidence and route challenges to active watchers.
use orbyn_contracts::{AttachDecisionEvidenceRequest, CrewDecision};

use super::validate_safe_text;
use crate::app::Core;
use crate::error::Result;

impl Core {
    pub fn crew_attach_decision_evidence(
        &self,
        project_id: &str,
        decision_id: &str,
        mut req: AttachDecisionEvidenceRequest,
    ) -> Result<CrewDecision> {
        self.decision_access(project_id)?;
        req.check_id = validate_safe_text(&req.check_id, 128, false, "checkId")?;
        req.tested_revision =
            validate_safe_text(&req.tested_revision, 128, false, "testedRevision")?;
        req.config_digest = validate_safe_text(&req.config_digest, 128, false, "configDigest")?;
        req.evidence_uri = match req.evidence_uri {
            Some(u) => Some(validate_safe_text(&u, 256, false, "evidenceUri")?),
            None => None,
        };
        let decision = self
            .store
            .attach_decision_evidence(project_id, decision_id, &req)?;
        if req.result != orbyn_contracts::DecisionEvidenceResult::Pass
            && decision.current_version_id.is_some()
            && (req.version_id.is_none() || req.version_id == decision.current_version_id)
        {
            self.mark_features_at_risk_for_change(project_id, &[], &[], &[decision_id.to_owned()])?;
            self.route_routines(
                project_id,
                orbyn_contracts::RoutineTriggerKind::DecisionChallenged,
                &req.tested_revision,
            )?;
            self.hook_decision_evidence(
                project_id,
                decision_id,
                &req.check_id,
                &req.tested_revision,
            );
        }
        Ok(decision)
    }
}
