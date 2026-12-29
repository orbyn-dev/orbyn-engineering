//! Pure, deterministic, IO-free Bug Immunity rule, capability, and ledger engine.

mod engine;
#[cfg(test)]
mod tests;

use std::fmt;

use orbyn_redaction::{Redactor, find_secret};
use serde::{Deserialize, Serialize};

use super::scenario::sha256_bytes;
pub use engine::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImmunityError {
    Invalid(&'static str),
    InvalidTransition(RuleState),
    InactiveRule(RuleState),
}

impl fmt::Display for ImmunityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ImmunityError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RuleState {
    #[default]
    Proposed,
    Active,
    Rejected,
    Retired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RulePattern {
    OwnershipHandoff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EffectivenessLedger {
    pub true_positives: u32,
    pub false_positives: u32,
    pub controls_passed: u32,
    pub controls_failed: u32,
}

impl EffectivenessLedger {
    pub fn record(&mut self, kind: ScheduleKind, v: &TransferVerdict) {
        use TransferVerdict::*;
        let inc = |x: &mut u32| *x = x.saturating_add(1);
        match (kind == ScheduleKind::StaleCompletionAttack, v) {
            (true, Fail(_)) => inc(&mut self.true_positives),
            (true, FalsePositive) => inc(&mut self.false_positives),
            (false, Pass) => inc(&mut self.controls_passed),
            (false, Fail(_) | FalsePositive) => {
                inc(&mut self.controls_failed);
                inc(&mut self.false_positives);
            }
            _ => {}
        }
    }
    pub fn false_positive_rate_permille(&self) -> u32 {
        let tot = u64::from(self.true_positives) + u64::from(self.false_positives);
        (u64::from(self.false_positives) * 1_000 / tot.max(1)) as u32
    }
    pub fn needs_review(&self) -> bool {
        self.false_positives > 0 || self.controls_failed > 0
    }
    pub fn recommend_retire(&self) -> bool {
        self.controls_failed > 0
            || self.false_positives >= 2
            || self.false_positive_rate_permille() >= 200
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImmunityRule {
    pub id: String,
    pub title: String,
    pub source_component: String,
    pub source_revision: String,
    pub pattern: RulePattern,
    pub state: RuleState,
    pub effectiveness: EffectivenessLedger,
    pub digest: String,
}

impl ImmunityRule {
    pub fn extract(
        id: &str,
        title: &str,
        src: &str,
        rev: &str,
        pat: RulePattern,
    ) -> Result<Self, ImmunityError> {
        let title = check("title", title, 160, true)?;
        let mut r = Self {
            id: id.into(),
            title,
            source_component: src.into(),
            source_revision: rev.into(),
            pattern: pat,
            state: RuleState::Proposed,
            effectiveness: EffectivenessLedger::default(),
            digest: String::new(),
        };
        r.digest = r.expected_digest();
        r.validate()?;
        Ok(r)
    }
    pub fn validate(&self) -> Result<(), ImmunityError> {
        check("id", &self.id, 64, false)?;
        check("sourceComponent", &self.source_component, 64, false)?;
        check("sourceRevision", &self.source_revision, 40, false)?;
        if check("title", &self.title, 160, true)? != self.title
            || self.digest != self.expected_digest()
        {
            return Err(ImmunityError::Invalid("rule"));
        }
        Ok(())
    }
    pub fn accept(&mut self) -> Result<(), ImmunityError> {
        self.go(RuleState::Proposed, RuleState::Active)
    }
    pub fn reject(&mut self) -> Result<(), ImmunityError> {
        self.go(RuleState::Proposed, RuleState::Rejected)
    }
    pub fn retire(&mut self) -> Result<(), ImmunityError> {
        self.go(RuleState::Active, RuleState::Retired)
    }
    fn go(&mut self, exp: RuleState, next: RuleState) -> Result<(), ImmunityError> {
        if self.state != exp {
            return Err(ImmunityError::InvalidTransition(self.state));
        }
        self.state = next;
        Ok(())
    }
    fn expected_digest(&self) -> String {
        let RulePattern::OwnershipHandoff = self.pattern;
        let s = format!(
            "{}\0{}\0{}\0{}\0ownership_handoff",
            self.id, self.title, self.source_component, self.source_revision
        );
        sha256_bytes(s.as_bytes())
            .map(|b| format!("{b:02x}"))
            .concat()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComponentCapability {
    pub component_id: String,
    pub owner_token_kind: String,
    pub start_op: String,
    pub transfer_op: String,
    pub complete_op: String,
    pub state_probe_op: String,
}

impl ComponentCapability {
    pub fn validate(&self) -> Result<(), ImmunityError> {
        check("componentId", &self.component_id, 64, false)?;
        check("ownerTokenKind", &self.owner_token_kind, 64, false)?;
        check("startOp", &self.start_op, 64, false)?;
        check("transferOp", &self.transfer_op, 64, false)?;
        check("completeOp", &self.complete_op, 64, false)?;
        check("stateProbeOp", &self.state_probe_op, 64, false)?;
        Ok(())
    }
    pub(crate) fn op_for(&self, s: StepOp) -> &str {
        match s {
            StepOp::StartWork => &self.start_op,
            StepOp::TransferOwnership => &self.transfer_op,
            StepOp::DeliverCompletion => &self.complete_op,
            StepOp::Probe => &self.state_probe_op,
        }
    }
}

fn check(field: &'static str, raw: &str, max: usize, title: bool) -> Result<String, ImmunityError> {
    if raw.chars().count() > max || raw.chars().any(char::is_control) {
        return Err(ImmunityError::Invalid(field));
    }
    let s = if title { raw.trim() } else { raw };
    let bad_c = |c: char| {
        if title {
            "/\\;|`$".contains(c)
        } else {
            !(c.is_ascii_alphanumeric() || "-_.".contains(c))
        }
    };
    let bad_id = !title && (s.starts_with('.') || s.ends_with('.') || s.contains(".."));
    let sec =
        find_secret(&serde_json::json!(s)).is_some() || !Redactor::locked().spans(s).is_empty();
    if s.is_empty() || s.chars().any(bad_c) || bad_id || sec {
        return Err(ImmunityError::Invalid(field));
    }
    Ok(s.into())
}
