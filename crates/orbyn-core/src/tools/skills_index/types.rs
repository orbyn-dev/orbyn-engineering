//! Types of the skills index: origin, versioned identity and the snapshot shape.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::tools::local_skills::LocalSkills;
use crate::util::sha256_hex;

use super::scan::Fingerprint;
/// Where a skill came from. A library name always wins over a device name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkillOrigin {
    Library,
    Device,
}

impl SkillOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Device => "device",
        }
    }
}

/// One tracked file beside a skill's SKILL.md, relative to the skill folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillFileDigest {
    pub relative_path: String,
    pub digest: String,
    pub bytes: u64,
}

/// The metadata a discovery result exposes for one skill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverySkill {
    pub name: String,
    pub origin: SkillOrigin,
    pub path: String,
    pub category: Option<String>,
    pub description: String,
    pub description_digest: String,
    pub body_digest: String,
    pub body_bytes: u64,
    pub referenced_files: Vec<SkillFileDigest>,
}

impl DiscoverySkill {
    /// Stable identity: the same skill name under a different origin is a different skill.
    pub fn identity(&self) -> String {
        format!("{}:{}", self.origin.as_str(), self.name)
    }
}

/// A validated entry in the index.
#[derive(Clone, Debug)]
pub struct IndexedSkill {
    pub name: String,
    pub origin: SkillOrigin,
    /// Relative path shown to callers: skills/<name>/SKILL.md or skills-local/<name>/SKILL.md.
    pub path: String,
    /// Skill folder relative to its origin root: skills/<name> for the library,
    /// <name> under skills-local.
    pub folder: String,
    pub category: Option<String>,
    pub description: String,
    pub description_digest: String,
    pub body_digest: String,
    pub body_bytes: u64,
    pub referenced_files: Vec<SkillFileDigest>,
}

impl IndexedSkill {
    pub fn identity(&self) -> String {
        format!("{}:{}", self.origin.as_str(), self.name)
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

/// A skill that could not be read in the latest scan. Never served as available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillOmission {
    pub name: String,
    pub origin: SkillOrigin,
    pub reason: &'static str,
}

/// One immutable, atomically published index snapshot.
#[derive(Clone, Debug)]
pub struct SkillIndex {
    /// Increases with every successful scan publication.
    pub generation: u64,
    /// False when any entry or referenced file could not be read (or the device area
    /// was unreadable). The snapshot is still usable, but callers must not treat an
    /// absent entry as a confirmed removal.
    pub complete: bool,
    pub entries: Vec<IndexedSkill>,
    /// Valid library names in catalog order, including entries that failed to scan:
    /// a same-named device skill never shadows one of these.
    pub(super) listed_library: Vec<String>,
    pub(super) listed_library_set: HashSet<String>,
    /// O(1) name lookup into `entries` (library wins over device).
    pub(super) by_name: HashMap<String, usize>,
    /// Precomputed inventory digest for O(1) `inventory_digest()` calls.
    pub(super) cached_digest: String,
    pub omitted: Vec<SkillOmission>,
    /// Scans started for this store, cumulative.
    pub scans: u64,
    /// SKILL.md content reads, cumulative.
    pub body_reads: u64,
    /// Referenced file content reads, cumulative.
    pub referenced_reads: u64,
    pub(super) fingerprint: Fingerprint,
}

impl SkillIndex {
    pub(super) fn build_lookups(
        entries: &[IndexedSkill],
        listed_library: &[String],
    ) -> (HashMap<String, usize>, HashSet<String>, String) {
        let mut by_name: HashMap<String, usize> = HashMap::with_capacity(entries.len());
        for (idx, entry) in entries.iter().enumerate() {
            let replace = by_name.get(&entry.name).is_none_or(|&prev| {
                entry.origin == SkillOrigin::Library && entries[prev].origin != SkillOrigin::Library
            });
            if replace {
                by_name.insert(entry.name.clone(), idx);
            }
        }
        (
            by_name,
            listed_library.iter().cloned().collect(),
            Self::compute_digest(entries),
        )
    }

    /// The one entry for name: a library entry always wins over a device entry.
    pub fn find(&self, name: &str) -> Option<&IndexedSkill> {
        self.by_name.get(name).map(|&idx| &self.entries[idx])
    }

    /// Whether the library catalog currently lists name, even when its files could
    /// not be read in this scan.
    pub fn library_listed(&self, name: &str) -> bool {
        self.listed_library_set.contains(name)
    }

    /// Every library name the catalog lists, in catalog order.
    pub fn library_names(&self) -> &[String] {
        &self.listed_library
    }

    /// A digest of the whole current inventory, for comparing assignments and showing a
    /// revision change once.
    pub fn inventory_digest(&self) -> String {
        self.cached_digest.clone()
    }

    fn compute_digest(entries: &[IndexedSkill]) -> String {
        let mut text = String::new();
        for entry in entries {
            text.push_str(&entry.identity());
            text.push(':');
            text.push_str(&entry.body_digest);
            text.push(':');
            for file in &entry.referenced_files {
                text.push_str(&file.relative_path);
                text.push('=');
                text.push_str(&file.digest);
                text.push(',');
            }
            text.push('\n');
        }
        sha256_hex(text.as_bytes())
    }

    pub fn discovery_skills(&self) -> Vec<DiscoverySkill> {
        self.entries.iter().map(IndexedSkill::discovery).collect()
    }

    pub(super) fn is_current(&self, library_root: Option<&Path>, local: &LocalSkills) -> bool {
        // An incomplete inventory is rescanned so a recovered read is picked up.
        self.complete && self.fingerprint.matches(library_root, local)
    }
}
