//! Scenario validation, schedule-shape checks and canonical digests.

use std::collections::HashSet;

use orbyn_redaction::{Redactor, find_secret};
use sha2::{Digest, Sha256};

use super::*;

impl ScenarioSpec {
    /// Builds a scenario with the default budget.
    pub fn new(
        title: impl Into<String>,
        fixture: FixtureKind,
        items: Vec<ScenarioItem>,
        rule: Rule,
        steps: Vec<ScenarioStep>,
        cache: CacheMode,
    ) -> Self {
        Self {
            title: title.into(),
            fixture,
            items,
            rule,
            steps,
            cache,
            budget: Budget::default(),
        }
    }

    /// Validates the whole scenario against the allowlisted bounds and the rule's
    /// minimum shape. This mirrors the core's normalization so the pure layer
    /// cannot accept a scenario the service would reject.
    pub fn validate(&self) -> Result<(), ScenarioError> {
        safe_line(&self.title, TITLE_MAX_CHARS).map_err(ScenarioError::Title)?;
        if !(MIN_ITEMS..=MAX_ITEMS).contains(&self.items.len()) {
            return Err(ScenarioError::ItemCount(self.items.len()));
        }
        let mut keys: Vec<&str> = Vec::with_capacity(self.items.len());
        for (index, item) in self.items.iter().enumerate() {
            let key = item.key.trim();
            safe_key(key).map_err(|reason| ScenarioError::ItemKey { index, reason })?;
            if keys.contains(&key) {
                return Err(ScenarioError::ItemKeyDuplicate(key.to_owned()));
            }
            keys.push(key);
            safe_line(&item.label, ITEM_TEXT_MAX_CHARS).map_err(|reason| {
                ScenarioError::ItemText {
                    index,
                    field: "label",
                    reason,
                }
            })?;
            safe_line(&item.title, ITEM_TEXT_MAX_CHARS).map_err(|reason| {
                ScenarioError::ItemText {
                    index,
                    field: "title",
                    reason,
                }
            })?;
        }
        self.validate_steps(&self.steps)?;
        self.budget.validate()
    }

    /// Validates a candidate step sequence for this scenario, including the rule's
    /// minimum shape. Exploration uses this so every generated schedule still
    /// expresses the rule; reduction uses the looser structural check.
    pub fn validate_steps(&self, steps: &[ScenarioStep]) -> Result<(), ScenarioError> {
        if !self.fixture.rule_matches(self.rule) {
            return Err(ScenarioError::RuleFixtureMismatch);
        }
        let keys: Vec<&str> = self.items.iter().map(|item| item.key.trim()).collect();
        validate_step_shape(steps, &keys)?;
        let selects: Vec<&str> = steps
            .iter()
            .filter_map(|step| match step {
                ScenarioStep::Select { item } => Some(item.trim()),
                _ => None,
            })
            .collect();
        let waits: Vec<&str> = steps
            .iter()
            .filter_map(|step| match step {
                ScenarioStep::WaitFor { item } => Some(item.trim()),
                _ => None,
            })
            .collect();
        match self.rule {
            Rule::Identity {
                detail,
                body,
                actions,
            } => {
                if !(detail || body || actions) {
                    return Err(ScenarioError::IdentityNeedsCheck);
                }
                let distinct: HashSet<&str> = selects.iter().copied().collect();
                if selects.len() < 2 || distinct.len() < 2 {
                    return Err(ScenarioError::IdentityNeedsTwoSelections);
                }
            }
            Rule::Completion => {
                if selects.is_empty()
                    || waits.is_empty()
                    || !waits.iter().any(|wait| selects.contains(wait))
                {
                    return Err(ScenarioError::CompletionNeedsWait);
                }
            }
            Rule::Preservation | Rule::Inheritance => {
                if selects.len() != 1 || !waits.iter().any(|wait| selects.contains(wait)) {
                    return Err(ScenarioError::RuleNeedsSelectionAndWait);
                }
            }
        }
        Ok(())
    }

    /// Structural validation for a replay schedule: open first, one to eight
    /// steps, known items and at least one selection. Reduction may drop the
    /// rule's minimum shape while the failure persists (for example an identity
    /// switch reducing to a single selection), so judging and shrinking use this
    /// check instead of `validate_steps`.
    pub fn validate_schedule_steps(&self, steps: &[ScenarioStep]) -> Result<(), ScenarioError> {
        let keys: Vec<&str> = self.items.iter().map(|item| item.key.trim()).collect();
        validate_step_shape(steps, &keys)?;
        if !steps
            .iter()
            .any(|step| matches!(step, ScenarioStep::Select { .. }))
        {
            return Err(ScenarioError::SelectRequired);
        }
        Ok(())
    }

    /// The last selected item: the requested target the rule observes.
    pub fn target(&self) -> Option<&str> {
        last_select(&self.steps)
    }

    /// Canonical bytes of the scenario content (title, fixture, items, rule,
    /// steps, cache) as compact JSON in a fixed field order.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Canonical<'a> {
            title: &'a str,
            fixture: FixtureKind,
            items: &'a [ScenarioItem],
            rule: Rule,
            steps: &'a [ScenarioStep],
            cache: CacheMode,
        }
        serde_json::to_vec(&Canonical {
            title: &self.title,
            fixture: self.fixture,
            items: &self.items,
            rule: self.rule,
            steps: &self.steps,
            cache: self.cache,
        })
        .expect("a scenario's canonical view is JSON-serializable")
    }

    /// Lower-case hex SHA-256 of `canonical_bytes`. The service's scenario
    /// digest additionally binds the format and fixture version/digest.
    pub fn canonical_digest(&self) -> String {
        hex(&Sha256::digest(self.canonical_bytes()))
    }
}

/// Why a scenario or schedule shape is rejected.
/// A display line: trimmed, bounded, without control characters or secrets.
/// Selector-looking text is harmless display text and stays allowed.
fn safe_line(text: &str, max: usize) -> Result<(), &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("is empty");
    }
    if text.chars().count() > max {
        return Err("is too long");
    }
    if text.chars().any(char::is_control) {
        return Err("contains a control character");
    }
    if find_secret(&serde_json::Value::String(text.to_owned())).is_some()
        || !Redactor::locked().spans(text).is_empty()
    {
        return Err("looks like a secret or credential");
    }
    Ok(())
}

fn safe_key(key: &str) -> Result<(), &'static str> {
    let key = key.trim();
    if key.is_empty() {
        return Err("is empty");
    }
    if key.chars().count() > ITEM_KEY_MAX_CHARS {
        return Err("is too long");
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err("uses unsupported characters");
    }
    Ok(())
}

fn validate_step_shape(steps: &[ScenarioStep], keys: &[&str]) -> Result<(), ScenarioError> {
    if steps.is_empty() {
        return Err(ScenarioError::StepsEmpty);
    }
    if steps.len() > MAX_STEPS {
        return Err(ScenarioError::StepsTooMany(steps.len()));
    }
    if !matches!(steps.first(), Some(ScenarioStep::Open {})) {
        return Err(ScenarioError::OpenNotFirst);
    }
    for (index, step) in steps.iter().enumerate() {
        match step {
            ScenarioStep::Open {} => {
                if index != 0 {
                    return Err(ScenarioError::OpenNotFirst);
                }
            }
            ScenarioStep::Select { item } | ScenarioStep::WaitFor { item } => {
                let key = item.trim();
                if !keys.contains(&key) {
                    return Err(ScenarioError::StepKeyUnknown(key.to_owned()));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn last_select(steps: &[ScenarioStep]) -> Option<&str> {
    steps.iter().rev().find_map(|step| match step {
        ScenarioStep::Select { item } => Some(item.as_str()),
        _ => None,
    })
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}
