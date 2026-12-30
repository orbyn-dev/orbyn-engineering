//! Autonomous fix-trigger adapter for Bug Immunity.
//!
//! Translates a confirmed fix event into bounded provisional evaluation requests without
//! creating permanent rules or mutating store state.

use std::collections::HashSet;

use orbyn_contracts::{ImmunityComponentCapability, ImmunityEvaluationRequest};

use super::ComponentCapability;
use crate::error::{CoreError, Result};
use crate::util::sha256_hex;

/// Maximum number of candidate target components scheduled from a single confirmed fix event.
pub const MAX_TRIGGER_TARGETS: usize = 8;

/// Confirmed fix metadata supplied to [`evaluate_fix_trigger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedFixEvent {
    pub rule_id: String,
    pub source_revision: String,
    pub fix_commit: String,
    pub source_component: String,
    pub candidate_targets: Vec<ComponentCapability>,
}

/// Bounded provisional evaluation plan produced by [`evaluate_fix_trigger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixTriggerPlan {
    pub rule_id: String,
    pub source_revision: String,
    pub fix_commit: String,
    pub source_component: String,
    pub requests: Vec<ImmunityEvaluationRequest>,
    pub total_candidates: usize,
    pub skipped_duplicates: usize,
    pub truncated: bool,
}

fn validate_token(field: &str, value: &str, max_len: usize) -> Result<()> {
    let valid = !value.is_empty()
        && value.chars().count() <= max_len
        && !value.chars().any(char::is_control)
        && !value.starts_with('.')
        && !value.ends_with('.')
        && !value.contains("..")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !valid {
        return Err(CoreError::Invalid(format!(
            "Invalid {field} in confirmed fix event."
        )));
    }
    Ok(())
}

fn wire_capability(cap: &ComponentCapability) -> ImmunityComponentCapability {
    ImmunityComponentCapability {
        component_id: cap.component_id.clone(),
        owner_token_kind: cap.owner_token_kind.clone(),
        start_op: cap.start_op.clone(),
        transfer_op: cap.transfer_op.clone(),
        complete_op: cap.complete_op.clone(),
        state_probe_op: cap.state_probe_op.clone(),
    }
}

/// Translates a confirmed fix event into bounded provisional [`ImmunityEvaluationRequest`]s.
/// Never creates permanent rules and never promotes provisional runs.
pub fn evaluate_fix_trigger(event: &ConfirmedFixEvent) -> Result<FixTriggerPlan> {
    validate_token("ruleId", &event.rule_id, 64)?;
    validate_token("sourceRevision", &event.source_revision, 40)?;
    validate_token("fixCommit", &event.fix_commit, 40)?;
    validate_token("sourceComponent", &event.source_component, 64)?;

    let total_candidates = event.candidate_targets.len();
    let mut seen = HashSet::new();
    let mut skipped_duplicates = 0usize;
    let mut truncated = false;
    let mut requests = Vec::new();

    for cap in &event.candidate_targets {
        cap.validate()
            .map_err(|err| CoreError::Invalid(err.to_string()))?;
        if !seen.insert(cap.component_id.clone()) {
            skipped_duplicates += 1;
            continue;
        }
        if requests.len() >= MAX_TRIGGER_TARGETS {
            truncated = true;
            continue;
        }
        let seed = format!(
            "{}\0{}\0{}\0{}",
            event.rule_id, event.source_revision, event.fix_commit, cap.component_id
        );
        let run_id = format!("prov-{}", &sha256_hex(seed.as_bytes())[..16]);
        requests.push(ImmunityEvaluationRequest {
            rule_id: event.rule_id.clone(),
            target: wire_capability(cap),
            target_revision: None,
            run_id: Some(run_id),
            provisional: Some(true),
        });
    }

    Ok(FixTriggerPlan {
        rule_id: event.rule_id.clone(),
        source_revision: event.source_revision.clone(),
        fix_commit: event.fix_commit.clone(),
        source_component: event.source_component.clone(),
        requests,
        total_candidates,
        skipped_duplicates,
        truncated,
    })
}
