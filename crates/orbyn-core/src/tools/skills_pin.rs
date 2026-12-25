//! Versioned skill identity, per-attempt pins and delivered-bytes evidence.
//!
//! A run resolves its allowed skills to origin, relative path and content digests
//! before dispatch. Later loads use that pinned identity: the source is never switched
//! by name, the original bytes are digest-checked and the delivered (possibly capped)
//! bytes carry their own digest, byte count and truncation flag. The content itself is
//! never written to logs; only identity, size and digest metadata are.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path};
use std::sync::{Arc, Mutex};

use orbyn_contracts::SkillSelectionBasis;

use crate::tools::skills_index::{DiscoverySkill, IndexedSkill, SkillFileDigest, SkillOrigin};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkillReadinessStatus {
    #[default]
    Ready,
    MissingMandatoryAsset,
    RuntimeMissing,
    PartialOptional,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillReadiness {
    pub status: SkillReadinessStatus,
    pub missing_assets: Vec<String>,
    pub missing_runtimes: Vec<String>,
    pub optional_diagnostics_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunReadinessSummary {
    pub total: usize,
    pub ready: usize,
    pub missing_mandatory_asset: usize,
    pub runtime_missing: usize,
    pub partial_optional: usize,
}

/// A skill resolved to source, path and content at assignment time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedSkill {
    pub name: String,
    pub origin: SkillOrigin,
    pub path: String,
    /// Skill folder relative to its origin root (library root or skills-local root).
    pub folder: String,
    pub category: Option<String>,
    pub description: String,
    pub description_digest: String,
    pub body_digest: String,
    pub body_bytes: u64,
    pub referenced_files: Vec<SkillFileDigest>,
    pub readiness: SkillReadiness,
}

impl PinnedSkill {
    pub fn from_indexed(entry: &IndexedSkill) -> Self {
        Self {
            name: entry.name.clone(),
            origin: entry.origin,
            path: entry.path.clone(),
            folder: entry.folder.clone(),
            category: entry.category.clone(),
            description: entry.description.clone(),
            description_digest: entry.description_digest.clone(),
            body_digest: entry.body_digest.clone(),
            body_bytes: entry.body_bytes,
            referenced_files: entry.referenced_files.clone(),
            readiness: SkillReadiness::default(),
        }
    }

    pub fn identity(&self) -> String {
        format!("{}:{}", self.origin.as_str(), self.name)
    }

    /// The pinned digest for a normalized relative file name.
    pub fn expected_digest(&self, file: &str) -> Option<&str> {
        if file == "SKILL.md" {
            return Some(self.body_digest.as_str());
        }
        self.referenced_files
            .iter()
            .find(|referenced| referenced.relative_path == file)
            .map(|referenced| referenced.digest.as_str())
    }

    pub fn discovery(&self) -> DiscoverySkill {
        DiscoverySkill {
            name: self.name.clone(),
            origin: self.origin,
            path: self.path.clone(),
            category: self.category.clone(),
            description: self.description.clone(),
            description_digest: self.description_digest.clone(),
            body_digest: self.body_digest.clone(),
            body_bytes: self.body_bytes,
            referenced_files: self.referenced_files.clone(),
        }
    }
}

/// The skills one attempt is pinned to. A running attempt reads only these identities.
#[derive(Clone, Debug)]
pub struct RunSkills {
    run_id: String,
    skills: BTreeMap<String, PinnedSkill>,
    allowed: Vec<String>,
    inventory_digest: String,
    complete: bool,
    /// The skill library revision generation this attempt resolved; 0 is the workspace
    /// library before any validated revision was published.
    library_generation: u64,
    /// Why each pinned skill was selected for this attempt (pin-time basis).
    selection_bases: BTreeMap<String, SkillSelectionBasis>,
}

impl RunSkills {
    pub fn new(
        run_id: impl Into<String>,
        allowed: &[String],
        skills: BTreeMap<String, PinnedSkill>,
        inventory_digest: String,
        complete: bool,
    ) -> Self {
        let selection_bases = skills_default_bases(&skills);
        Self {
            run_id: run_id.into(),
            skills,
            allowed: allowed.to_vec(),
            inventory_digest,
            complete,
            library_generation: 0,
            selection_bases,
        }
    }

    /// Record why each pinned skill was selected. Pin-time bases are explicit profile,
    /// default allowance or approved device; optional discovery is decided at load time.
    pub fn with_selection_bases(mut self, bases: BTreeMap<String, SkillSelectionBasis>) -> Self {
        self.selection_bases = bases;
        self
    }

    pub fn selection_basis(&self, name: &str) -> Option<SkillSelectionBasis> {
        self.selection_bases.get(name).copied()
    }

    /// Pin this attempt to the library revision generation it resolved against.
    pub fn with_library_generation(mut self, generation: u64) -> Self {
        self.library_generation = generation;
        self
    }

    pub fn library_generation(&self) -> u64 {
        self.library_generation
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn get(&self, name: &str) -> Option<&PinnedSkill> {
        self.skills.get(name)
    }

    pub fn entries(&self) -> impl Iterator<Item = &PinnedSkill> {
        self.skills.values()
    }

    pub fn allowed(&self) -> &[String] {
        &self.allowed
    }

    pub fn inventory_digest(&self) -> &str {
        &self.inventory_digest
    }

    /// Whether the inventory this pin was resolved from was complete.
    pub fn complete(&self) -> bool {
        self.complete
    }

    pub fn readiness_summary(&self) -> RunReadinessSummary {
        let mut s = RunReadinessSummary {
            total: self.skills.len(),
            ..Default::default()
        };
        for skill in self.skills.values() {
            match skill.readiness.status {
                SkillReadinessStatus::Ready => s.ready += 1,
                SkillReadinessStatus::MissingMandatoryAsset => s.missing_mandatory_asset += 1,
                SkillReadinessStatus::RuntimeMissing => s.runtime_missing += 1,
                SkillReadinessStatus::PartialOptional => s.partial_optional += 1,
            }
        }
        s
    }
}

fn skills_default_bases(
    skills: &BTreeMap<String, PinnedSkill>,
) -> BTreeMap<String, SkillSelectionBasis> {
    skills
        .keys()
        .map(|name| (name.clone(), SkillSelectionBasis::DefaultAllowed))
        .collect()
}

/// In-memory pins by run id. A pin lives for its attempt; a closed run is forgotten and
/// pruned when another assignment pins.
#[derive(Default)]
pub struct SkillPinStore {
    pins: Mutex<HashMap<String, Arc<RunSkills>>>,
}

impl SkillPinStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, run_id: &str) -> Option<Arc<RunSkills>> {
        self.pins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .cloned()
    }

    pub fn insert(&self, run: Arc<RunSkills>) {
        self.pins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(run.run_id().to_owned(), run);
    }

    pub fn forget(&self, run_id: &str) -> Option<Arc<RunSkills>> {
        self.pins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(run_id)
    }

    /// Keeps only pins the caller still wants and returns the removed ones so the
    /// library store can release their generations.
    pub fn retain(&self, keep: impl Fn(&str) -> bool) -> Vec<Arc<RunSkills>> {
        let mut pins = self
            .pins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let removed: Vec<Arc<RunSkills>> = pins
            .iter()
            .filter(|(run_id, _)| !keep(run_id))
            .map(|(_, pin)| pin.clone())
            .collect();
        pins.retain(|run_id, _| keep(run_id));
        removed
    }

    pub fn len(&self) -> usize {
        self.pins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Why a pinned skill could not be served. Every reason is metadata-only and says what
/// the caller should do; none leaks file content or absolute paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillUnavailableReason {
    NotAllowed,
    NotInInventory,
    Revoked,
    SourceChanged,
    RevisionChanged,
    Missing,
    Unreadable,
    NotPartOfPinnedRevision,
    InventoryUnavailable,
    TooLarge,
}

impl SkillUnavailableReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotAllowed => "not_allowed",
            Self::NotInInventory => "not_in_inventory",
            Self::Revoked => "revoked",
            Self::SourceChanged => "source_changed",
            Self::RevisionChanged => "revision_changed",
            Self::Missing => "missing",
            Self::Unreadable => "unreadable",
            Self::NotPartOfPinnedRevision => "not_part_of_pinned_revision",
            Self::InventoryUnavailable => "inventory_unavailable",
            Self::TooLarge => "too_large",
        }
    }

    pub fn message(self, name: &str) -> String {
        match self {
            Self::NotAllowed | Self::Revoked => format!(
                "Skill {name} is no longer available to this attempt. Ask the Chief to replan or start a new attempt."
            ),
            Self::NotInInventory => format!(
                "Skill {name} was not part of this attempt's pinned inventory. Ask the Chief to replan or start a new attempt."
            ),
            Self::SourceChanged | Self::RevisionChanged => format!(
                "The pinned revision of skill {name} is no longer available because its source or content changed. Ask the Chief to replan or start a new attempt."
            ),
            Self::Missing | Self::Unreadable => format!(
                "The pinned revision of skill {name} could not be read from its source. Ask the Chief to replan or start a new attempt."
            ),
            Self::NotPartOfPinnedRevision => format!(
                "That file is not part of the pinned revision of skill {name}. Ask the Chief to replan or start a new attempt."
            ),
            Self::InventoryUnavailable => format!(
                "The skills inventory is unavailable, so skill {name} cannot be verified for this attempt. Ask the Chief to replan or start a new attempt."
            ),
            Self::TooLarge => format!("The pinned revision of skill {name} is over its read cap."),
        }
    }
}

/// A pinned read that refused service, with the reason recorded on the run.
#[derive(Clone, Debug)]
pub struct SkillUnavailable {
    pub reason: SkillUnavailableReason,
    pub skill: String,
}

impl SkillUnavailable {
    pub fn new(reason: SkillUnavailableReason, skill: &str) -> Self {
        Self {
            reason,
            skill: skill.to_owned(),
        }
    }

    pub fn message(&self) -> String {
        self.reason.message(&self.skill)
    }
}

/// Exactly what the authenticated MCP binding returns for one skill file. The text is
/// already capped to the MCP result limit; original and delivered digests/sizes and the
/// truncation flag stay separate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServedSkill {
    pub text: String,
    pub original_bytes: u64,
    pub delivered_bytes: u64,
    pub original_digest: String,
    pub delivered_digest: String,
    pub truncated: bool,
    pub source: &'static str,
    pub file: String,
    /// The pinned digest of the loaded file (equals the original digest on success).
    pub body_digest: String,
    pub pinned: bool,
}

/// Normalize and validate a skill-relative file name. Only plain normal components
/// inside the skill folder are accepted; parent segments, absolute paths, prefixes and
/// empty names are refused.
pub fn normalize_skill_file(file: Option<&str>) -> Option<String> {
    let relative = Path::new(file.unwrap_or("SKILL.md"));
    let mut parts = Vec::new();
    for part in relative.components() {
        match part {
            Component::Normal(name) => {
                let text = name.to_str()?;
                if text.is_empty() || text.len() > 255 {
                    return None;
                }
                parts.push(text.to_owned());
            }
            _ => return None,
        }
    }
    if parts.is_empty() || parts.join("/").len() > 512 {
        return None;
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod selection_tests;

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod tests;
