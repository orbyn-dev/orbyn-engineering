//! The selected-skills source row in `context.injection`: the pinned inventory plus
//! why each skill was pinned. Metadata only: names, origin, basis and digests; never
//! descriptions, bodies or the caller's purpose (which is recorded on load receipts).

use orbyn_contracts::{ContextSelectedSkill, SkillSelectionBasis};
use serde_json::{Value, json};

use crate::tools::skills_pin::RunSkills;

use super::EvidenceLevel;

/// Most explicitly requested skill names listed in one event; the rest are counted.
const MAX_EXPLICIT_SKILLS: usize = 50;
/// Most selected skills listed with their pin-time basis; the rest are counted.
const MAX_SELECTED_SKILLS: usize = 50;

fn previous_skill_version(previous: Option<&Value>) -> Option<String> {
    let sources = previous?.get("sources")?.as_array()?;
    sources.iter().find_map(|source| {
        (source.get("kind").and_then(Value::as_str) == Some("skills"))
            .then(|| {
                source
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten()
    })
}

/// Build the `skills` source row when the attempt has a pinned inventory. `selected`
/// carries each pinned skill's pin-time basis (explicit profile, default allowance or
/// approved device); `optional_discovery` is a load-time basis and appears on receipts.
pub(super) fn source(
    pin: Option<&RunSkills>,
    explicit_skills: Option<&[String]>,
    previous: Option<&Value>,
) -> Option<Value> {
    let pin = pin?;
    let mut source = json!({
        "kind": "skills",
        "name": "selected_skills",
        "origin": "skills_inventory",
        "version": pin.inventory_digest(),
        "count": pin.entries().count(),
        "inventory_complete": pin.complete(),
        "evidence": EvidenceLevel::Selected.as_str(),
    });
    if let Some(previous) = previous_skill_version(previous) {
        source["unchanged"] = json!(previous == pin.inventory_digest());
    }
    if let Some(explicit) = explicit_skills {
        let listed: Vec<&str> = explicit
            .iter()
            .take(MAX_EXPLICIT_SKILLS)
            .map(String::as_str)
            .collect();
        source["required"] = json!(listed);
        source["required_count"] = json!(explicit.len());
    }
    let selected: Vec<ContextSelectedSkill> = pin
        .entries()
        .map(|skill| ContextSelectedSkill {
            name: skill.name.clone(),
            origin: skill.origin.as_str().to_owned(),
            selection_basis: pin
                .selection_basis(&skill.name)
                .unwrap_or(SkillSelectionBasis::DefaultAllowed),
        })
        .collect();
    let total = selected.len();
    source["selected"] = json!(
        selected
            .into_iter()
            .take(MAX_SELECTED_SKILLS)
            .collect::<Vec<_>>()
    );
    source["selected_count"] = json!(total);
    if total > MAX_SELECTED_SKILLS {
        source["selected_omitted"] = json!(total - MAX_SELECTED_SKILLS);
    }
    Some(source)
}
