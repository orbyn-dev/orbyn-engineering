//! Skills are read in place from the workspace library. Engines with native
//! discovery find them on their own; this service backs the MCP tools, the
//! bootstrap list and the settings view, and lays out the per-run copy of the
//! device-local skills native discovery also sees. A skill's identity is the
//! library's revision plus its dirty flag.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{SkillDelivery, SkillPackStatus, SkillProfile, SkillSummary};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::project::workspace::{Workspace, native_skills_available};
use crate::redaction::Redactor;
use crate::store::Store;
use crate::tools::local_skills::{LocalSkill, LocalSkillWrite, LocalSkills};
use crate::tools::skills_index::{SkillIndex, SkillIndexStore, SkillOrigin, discovery, search_all};
use crate::tools::skills_pin::{PinnedSkill, RunSkills, SkillPinStore};
use crate::tools::skills_refresh::{
    SkillLibraryRefresh, SkillLibraryRefreshOutcome, SkillLibraryStore,
};

mod inventory;
mod load;

pub const DEFAULT_PROFILE: &str = "default";

#[derive(Clone, Debug, PartialEq)]
pub struct LibrarySkill {
    pub name: String,
    pub category: String,
    pub description: String,
}

/// How this run's engine gets its skills.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillRoute {
    /// False sends the engine to the MCP tools.
    pub native: bool,
    pub selection: Vec<String>,
    /// A chosen profile rather than the default set.
    pub limited: bool,
}

pub struct SkillService {
    store: Arc<Store>,
    workspace: Arc<Workspace>,
    /// The device-local skills an approved Crew proposal wrote (local_skills), outside
    /// the library so they never change its revision or dirty flag.
    local: LocalSkills,
    /// The metadata index of both sources, built once and reused across agents.
    index: SkillIndexStore,
    /// Per-attempt pinned inventories, by run id.
    pins: SkillPinStore,
    /// The last inventory each thread saw, for one revision-change notice.
    inventory_seen: Mutex<HashMap<String, SeenInventory>>,
    /// Published skill library revisions; when empty the workspace library is used.
    revisions: SkillLibraryStore,
}

#[derive(Clone, Debug)]
struct SeenInventory {
    digest: String,
    complete: bool,
    entries: BTreeMap<String, String>,
}

/// Reads `name` and `description` from the leading `---` block of a SKILL.md.
pub fn parse_frontmatter(text: &str) -> Option<(String, String)> {
    let body = text.strip_prefix("---")?;
    let end = body.find("\n---")?;
    let mut name = None;
    let mut description = None;
    for line in body[..end].lines() {
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
                .map_or_else(|| value.to_owned(), |inner| inner.replace("\\\"", "\""));
            match key.trim() {
                "name" => name = Some(value),
                "description" => description = Some(value),
                _ => {}
            }
        }
    }
    Some((name?, description.unwrap_or_default()))
}

/// REA and social skills are specialist choices.
pub fn default_selection(skills: &[LibrarySkill]) -> BTreeSet<String> {
    skills
        .iter()
        .filter(|skill| {
            let category = skill.category.to_lowercase();
            !(category.contains("rea") && category.contains("maintenance"))
                && !category.contains("social")
                && !skill.name.starts_with("rea-")
                && !skill.name.starts_with("social-")
        })
        .map(|skill| skill.name.clone())
        .collect()
}

/// Native discovery needs the engine to support it and the links to exist.
pub fn route_is_native(supported: &[SkillDelivery], links_ok: bool) -> bool {
    links_ok && supported.contains(&SkillDelivery::NativeSkillRoot)
}

impl SkillService {
    pub fn new(store: Arc<Store>, workspace: Arc<Workspace>, data_dir: PathBuf) -> Self {
        let local = LocalSkills::new(&data_dir, store.clone());
        let revisions = SkillLibraryStore::open(&data_dir);
        Self {
            store,
            workspace,
            local,
            index: SkillIndexStore::new(),
            pins: SkillPinStore::new(),
            inventory_seen: Mutex::new(HashMap::new()),
            revisions,
        }
    }

    /// Fetch, validate and publish a pinned skill library revision. New assignments read
    /// the published revision; existing pins keep reading the generation they started on.
    pub async fn refresh_library(
        &self,
        request: SkillLibraryRefresh,
    ) -> Result<SkillLibraryRefreshOutcome> {
        self.revisions.refresh(request).await
    }

    /// The current validated index snapshot, built outside the chat render path.
    fn index(&self) -> Result<Arc<SkillIndex>> {
        let root = self.library_root()?;
        self.index.snapshot(root.as_deref(), &self.local)
    }

    pub fn catalog(&self) -> Result<Vec<LibrarySkill>> {
        let index = self.index()?;
        Ok(index
            .entries
            .iter()
            .filter(|entry| entry.origin == SkillOrigin::Library)
            .map(|entry| LibrarySkill {
                name: entry.name.clone(),
                category: entry.category.clone().unwrap_or_default(),
                description: entry.description.clone(),
            })
            .collect())
    }

    pub async fn status(&self) -> Result<SkillPackStatus> {
        let Ok(Some(root)) = self.library_root() else {
            return Ok(SkillPackStatus {
                version: String::new(),
                digest: String::new(),
                signature_valid: false,
                source: None,
                skills: Vec::new(),
            });
        };
        let (revision, dirty) = match self.revisions.current() {
            Some(current) => (current.revision, false),
            None => self.workspace.identity().await?,
        };
        let skills = self.catalog()?;
        let enabled = default_selection(&skills);
        let short: String = revision.chars().take(12).collect();
        Ok(SkillPackStatus {
            version: if dirty {
                format!("{short}-dirty")
            } else {
                short
            },
            digest: revision,
            signature_valid: true,
            source: Some(root.to_string_lossy().into_owned()),
            skills: skills
                .into_iter()
                .map(|skill| SkillSummary {
                    enabled: enabled.contains(&skill.name),
                    name: skill.name,
                    category: skill.category,
                    description: skill.description,
                })
                .collect(),
        })
    }

    pub fn profiles(&self) -> Result<Vec<SkillProfile>> {
        let mut profiles = vec![SkillProfile {
            id: DEFAULT_PROFILE.into(),
            name: "Default".into(),
            skills: default_selection(&self.catalog()?).into_iter().collect(),
        }];
        profiles.extend(self.store.list_profiles()?);
        Ok(profiles)
    }

    fn selection(&self, profile: Option<&str>) -> Result<Vec<String>> {
        match profile {
            None | Some(DEFAULT_PROFILE) => {
                Ok(default_selection(&self.catalog()?).into_iter().collect())
            }
            Some(id) => {
                let profile = self
                    .store
                    .profile(id)?
                    .ok_or_else(|| CoreError::NotFound("skill profile".into()))?;
                // Saved profiles may outlive a library refresh. Preserve the user's full
                // selection in order rather than silently dropping a removed name: a required
                // pin names it as missing, a plain pin pins what resolved, and a load of the
                // missing name is refused. A limited route never merges a local skill, so a
                // removed library name can never be resurrected by one.
                Ok(profile.skills)
            }
        }
    }

    pub fn route(&self, supported: &[SkillDelivery], profile: Option<&str>) -> Result<SkillRoute> {
        let root = self.library_root()?.ok_or(CoreError::WorkspaceRequired)?;
        Ok(SkillRoute {
            native: route_is_native(supported, native_skills_available(&root)),
            selection: self.selection(profile)?,
            limited: profile.is_some_and(|id| id != DEFAULT_PROFILE),
        })
    }

    /// Lays out a read-only copy of the readable device-local skills for an engine that
    /// discovers skills natively, and says whether it wrote one. Only a native,
    /// default-profile route gets a copy, the same rule `tool_selection` applies. The copy
    /// at `dir` is rebuilt on every call, holds only each skill's `SKILL.md`, and is a
    /// plain file tree, never a link: nothing a run does to it reaches `skills-local`. A
    /// skill whose name the library holds, one over the read cap, or one the locked secret
    /// scan hits is left out. When no skill is copied the call answers `false` and `dir`
    /// does not exist.
    pub fn local_view(&self, route: &SkillRoute, dir: &Path) -> Result<bool> {
        if !route.native || route.limited {
            return Ok(false);
        }
        match std::fs::remove_dir_all(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let index = self.index()?;
        let library: BTreeSet<String> = index.library_names().iter().cloned().collect();
        let skills = match self.local.list() {
            Ok(skills) => skills,
            Err(error) => {
                tracing::warn!(%error, "the skills-local area could not be read; no local skills were copied");
                return Ok(false);
            }
        };
        let mut written = false;
        for skill in skills {
            if library.contains(&skill.name) {
                continue;
            }
            // The read enforces the 64 KiB cap and stays inside the skill's own folder.
            let Ok(text) = self.local.read(&skill.name, None) else {
                continue;
            };
            if Redactor::locked().class_of(&text).is_some() {
                continue;
            }
            let folder = dir.join(".claude/skills").join(&skill.name);
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join("SKILL.md"), text)?;
            written = true;
        }
        Ok(written)
    }

    /// The skill names a run's MCP `skill_search` and `skill_load` tools may serve: the
    /// route's own selection, plus the device-local skills an approved Crew proposal wrote
    /// while the thread uses the default profile. A chosen profile stays what it names, so
    /// a local skill is never delivered where the person limited the thread. A damaged or
    /// unreadable local area never fails the run: it is logged and the route's own
    /// selection is served.
    pub fn tool_selection(&self, route: &SkillRoute) -> Result<Vec<String>> {
        let mut names = route.selection.clone();
        if route.limited {
            return Ok(names);
        }
        // The index already excludes a device skill whose name the library lists,
        // whether or not that library entry could be read in this scan.
        let index = self.index()?;
        let library: BTreeSet<String> = index.library_names().iter().cloned().collect();
        let local: Vec<String> = index
            .entries
            .iter()
            .filter(|entry| entry.origin == SkillOrigin::Device)
            .map(|entry| entry.name.clone())
            .filter(|name| !names.contains(name) && !library.contains(name))
            .collect();
        names.extend(local);
        Ok(names)
    }

    /// Writes a skill an approved Crew proposal stores in `skills-local`. This is the
    /// area's one writer; the Crew proposals service calls it when a person approves and
    /// maps its `Refused` errors to its own answer. A name the shared library holds is
    /// reserved, so a local skill never shadows one in `skill_load`.
    pub fn write_local_skill(&self, write: LocalSkillWrite) -> Result<LocalSkill> {
        let reserved: Vec<String> = self.index()?.library_names().to_vec();
        self.local.write(write, &reserved)
    }

    /// Whether `skills-local` holds a readable skill of this name, so a lesson that became a skill can leave the
    /// brief while that skill exists and return when its folder is removed. Reads the device only.
    pub fn local_skill_exists(&self, name: &str) -> bool {
        self.local.contains(name)
    }

    pub fn search(&self, query: &str, allowed: &[String]) -> Result<Vec<Value>> {
        let index = self.index()?;
        Ok(search_all(&index.discovery_skills(), allowed, query))
    }

    /// One ranked, paginated discovery page within the optional catalog budget. The
    /// result carries identity (origin, path, digests), the match total, the next offset
    /// for entries the budget left out, and whether the inventory is complete.
    pub fn discover(
        &self,
        query: &str,
        allowed: &[String],
        offset: usize,
        limit: usize,
    ) -> Result<Value> {
        let index = self.index()?;
        Ok(discovery(
            &index.discovery_skills(),
            allowed,
            query,
            offset,
            limit,
            index.complete,
        ))
    }

    /// Resolve and pin the allowed skills for one attempt before dispatch. A running
    /// attempt keeps this snapshot; a new attempt resolves the latest inventory. When
    /// `require_all` is true (an explicit profile selection), every selected name must
    /// resolve or the attempt stops before it starts.
    pub fn pin_run(&self, run_id: &str, allowed: &[String], require_all: bool) -> Result<()> {
        self.ensure_pin(run_id, allowed, require_all).map(|_| ())
    }

    /// The attempt's pinned inventory, when one was resolved at assignment.
    pub fn pinned(&self, run_id: &str) -> Option<Arc<RunSkills>> {
        self.pins.get(run_id)
    }

    /// Drop the pinned inventory of an attempt that has ended.
    pub fn forget_run(&self, run_id: &str) {
        self.pins.forget(run_id);
    }

    fn ensure_pin(
        &self,
        run_id: &str,
        allowed: &[String],
        require_all: bool,
    ) -> Result<Arc<RunSkills>> {
        // A retried start of the same run keeps the assignment's original pin.
        if let Some(pin) = self.pins.get(run_id) {
            return Ok(pin);
        }
        let index = self.index()?;
        let generation = self.revisions.generation();
        let mut skills = BTreeMap::new();
        let mut missing = Vec::new();
        for name in allowed {
            match index.find(name) {
                Some(entry) => {
                    skills.insert(name.clone(), PinnedSkill::from_indexed(entry));
                }
                None => missing.push(name.clone()),
            }
        }
        if require_all && !missing.is_empty() {
            return Err(CoreError::Invalid(format!(
                "Selected skill{} unavailable: {}. Update the skill profile or the library before sending.",
                if missing.len() == 1 { " is" } else { "s are" },
                missing.join(", ")
            )));
        }
        let pin = Arc::new(
            RunSkills::new(
                run_id,
                allowed,
                skills,
                index.inventory_digest(),
                index.complete,
            )
            .with_library_generation(generation),
        );
        self.pins.insert(pin.clone());
        // A closed run's pin is no longer useful; keep active attempts only (and this
        // new one, which may be a warm-process placeholder not yet in the store).
        let active: Vec<String> = self
            .store
            .active_runs()
            .map(|runs| runs.into_iter().map(|run| run.id).collect())
            .unwrap_or_default();
        self.pins
            .retain(|pin_run| pin_run == run_id || active.iter().any(|id| id == pin_run));
        Ok(pin)
    }

    /// The allowed names for a thread's current policy, from the current index.
    /// A removed/changed profile resolves to an empty set (fail closed).
    fn current_allowed(&self, profile: Option<&str>, index: &SkillIndex) -> Vec<String> {
        match profile {
            None | Some(DEFAULT_PROFILE) => {
                let library: Vec<LibrarySkill> = index
                    .entries
                    .iter()
                    .filter(|entry| entry.origin == SkillOrigin::Library)
                    .map(|entry| LibrarySkill {
                        name: entry.name.clone(),
                        category: entry.category.clone().unwrap_or_default(),
                        description: entry.description.clone(),
                    })
                    .collect();
                let mut allowed: Vec<String> = default_selection(&library).into_iter().collect();
                for entry in index
                    .entries
                    .iter()
                    .filter(|entry| entry.origin == SkillOrigin::Device)
                {
                    if !allowed.contains(&entry.name) && !index.library_listed(&entry.name) {
                        allowed.push(entry.name.clone());
                    }
                }
                allowed
            }
            Some(id) => self.selection(Some(id)).unwrap_or_default(),
        }
    }

    /// Diff the current inventory against the last one this thread saw. The first call
    /// records a baseline; later calls return one small metadata-only change event when
    /// the inventory or its completeness changed. Never includes file content.
    pub fn note_inventory_change(&self, thread_id: &str) -> Option<Value> {
        let index = self.index().ok()?;
        let entries: BTreeMap<String, String> = index
            .entries
            .iter()
            .map(|entry| {
                let mut value = format!("{}|{}", entry.body_digest, entry.description_digest);
                for file in &entry.referenced_files {
                    value.push('|');
                    value.push_str(&file.relative_path);
                    value.push('=');
                    value.push_str(&file.digest);
                }
                (entry.identity(), value)
            })
            .collect();
        let digest = index.inventory_digest();
        let mut seen = self
            .inventory_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(previous) = seen.get(thread_id).cloned() else {
            seen.insert(
                thread_id.to_owned(),
                SeenInventory {
                    digest,
                    complete: index.complete,
                    entries,
                },
            );
            return None;
        };
        if previous.digest == digest && previous.complete == index.complete {
            return None;
        }
        let added: Vec<String> = entries
            .keys()
            .filter(|name| !previous.entries.contains_key(*name))
            .cloned()
            .collect();
        let removed: Vec<String> = previous
            .entries
            .keys()
            .filter(|name| !entries.contains_key(*name))
            .cloned()
            .collect();
        let changed: Vec<String> = entries
            .iter()
            .filter(|(name, value)| previous.entries.get(*name).is_some_and(|old| old != *value))
            .map(|(name, _)| name.clone())
            .collect();
        seen.insert(
            thread_id.to_owned(),
            SeenInventory {
                digest,
                complete: index.complete,
                entries,
            },
        );
        Some(inventory::inventory_change_value(
            added,
            removed,
            changed,
            index.complete,
        ))
    }

    /// Ranked discovery for a running attempt: only the pinned inventory that is still
    /// authorized and whose pinned revision still matches the current inventory is
    /// listed. A removed or switched skill and a revoked choice are never offered.
    pub fn search_for_run(
        &self,
        scope: &crate::governance::approvals::RunScope,
        query: &str,
        offset: usize,
        limit: usize,
        allowed: &[String],
    ) -> Result<Value> {
        let pin = self.ensure_pin(&scope.run_id, allowed, false)?;
        let index = self.index().ok();
        let old_generation = pin.library_generation() != self.revisions.generation();
        let current = match (&index, self.store.thread(&scope.thread_id).ok()) {
            (Some(index), Some(thread)) => {
                self.current_allowed(thread.skill_profile.as_deref(), index)
            }
            _ => allowed.to_vec(),
        };
        let mut skills = Vec::new();
        for name in allowed {
            let Some(pinned) = pin.get(name) else {
                continue;
            };
            if !current.iter().any(|current| current == name) {
                continue;
            }
            if old_generation && pinned.origin == SkillOrigin::Library {
                // The current catalog may have removed the skill; a complete scan that no
                // longer lists it revokes it for old attempts too. A changed body does not.
                if let Some(index) = &index
                    && index.complete
                    && !index.library_listed(name)
                {
                    continue;
                }
                if self
                    .library_root_for_generation(pin.library_generation())
                    .ok()
                    .flatten()
                    .is_some()
                {
                    skills.push(pinned.discovery());
                }
                continue;
            }
            let Some(index) = &index else {
                continue;
            };
            if let Some(entry) = index.find(name)
                && entry.origin == pinned.origin
                && entry.body_digest == pinned.body_digest
            {
                skills.push(pinned.discovery());
            }
        }
        let complete = pin.complete() && index.as_ref().is_some_and(|index| index.complete);
        Ok(discovery(&skills, allowed, query, offset, limit, complete))
    }

    /// The identity digest (SKILL.md body) for an allowed skill, from the index. Unlike
    /// `load`, this reads no file content and never resolves a stale name to another
    /// source.
    pub fn indexed_body_digest(&self, name: &str, allowed: &[String]) -> Option<String> {
        if !allowed.iter().any(|skill| skill == name) {
            return None;
        }
        self.index()
            .ok()?
            .find(name)
            .map(|entry| entry.body_digest.clone())
    }
}

#[cfg(test)]
mod tests;
