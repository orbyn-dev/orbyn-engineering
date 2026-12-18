//! Optional discovery state and bounded, redacted selection purposes for skill loads.
//!
//! A pin records the basis it resolved under (explicit profile, default allowance or
//! approved device). Optional discovery happens during the attempt, after the pin: a
//! search marks the attempt as using optional discovery and a load may supply a short,
//! redacted purpose. Neither is ever derived from the user prompt or skill content.

use std::collections::HashMap;

use orbyn_contracts::SkillSelectionBasis;

use crate::crew::{find_secret, redact};
use crate::tools::skills_pin::RunSkills;

use super::SkillService;

/// Longest purpose kept, in Unicode scalar values. The stored value is one line.
pub(super) const MAX_PURPOSE_CHARS: usize = 160;

#[derive(Clone, Debug, Default)]
pub(super) struct RunSelection {
    /// A `skill_search` ran in this attempt, so later loads are optional discovery.
    pub(super) searched: bool,
    /// The sanitized purpose from the last search, used when a load supplies none.
    pub(super) purpose: Option<String>,
}

/// Bound and redact a purpose supplied by the tool caller. Control characters become
/// spaces, whitespace collapses to one line, secrets are replaced by `redact` and the
/// text is cut at `MAX_PURPOSE_CHARS`; an empty or still-secret value is dropped.
pub(super) fn clean_purpose(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let redacted = redact(raw);
    let single: String = redacted
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>();
    let cleaned = single.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return None;
    }
    let text: String = cleaned.chars().take(MAX_PURPOSE_CHARS).collect();
    let text = text.trim();
    if text.is_empty() || find_secret(&serde_json::json!(text)).is_some() {
        return None;
    }
    Some(text.to_owned())
}

impl SkillService {
    /// Remember that this attempt used optional discovery. A purpose supplied to the
    /// search is carried to the next load in the attempt unless that load sets its own.
    pub(crate) fn note_skill_search(&self, run_id: &str, purpose: Option<&str>) {
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = selection.entry(run_id.to_owned()).or_default();
        state.searched = true;
        if let Some(purpose) = clean_purpose(purpose) {
            state.purpose = Some(purpose);
        }
    }

    /// Resolve the load-time basis and optional purpose for one skill load. Explicit
    /// profile and approved-device pins keep their basis; a default-allowed skill becomes
    /// `optional_discovery` once a search ran or a purpose was supplied.
    pub(super) fn resolve_load_selection(
        &self,
        run_id: &str,
        pin: &RunSkills,
        name: &str,
        purpose: Option<&str>,
    ) -> (SkillSelectionBasis, Option<String>) {
        let pin_basis = pin
            .selection_basis(name)
            .unwrap_or(SkillSelectionBasis::DefaultAllowed);
        let clean = clean_purpose(purpose);
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = selection.entry(run_id.to_owned()).or_default();
        let effective_purpose = clean.clone().or_else(|| state.purpose.clone());
        let basis = match pin_basis {
            SkillSelectionBasis::ExplicitProfile | SkillSelectionBasis::DeviceApproved => pin_basis,
            SkillSelectionBasis::DefaultAllowed | SkillSelectionBasis::OptionalDiscovery => {
                if state.searched || clean.is_some() {
                    SkillSelectionBasis::OptionalDiscovery
                } else {
                    SkillSelectionBasis::DefaultAllowed
                }
            }
        };
        (basis, effective_purpose)
    }

    /// Forget the attempt's optional-discovery state when its pin ends.
    pub(super) fn forget_selection(&self, run_id: &str) {
        self.selection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(run_id);
    }
}

/// Map of per-run optional-discovery state.
pub(super) type SelectionState = HashMap<String, RunSelection>;
