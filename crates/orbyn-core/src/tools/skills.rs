//! Skills are read in place from the workspace library. Engines with native
//! discovery find them on their own; this service backs the MCP tools, the
//! bootstrap list and the settings view, and lays out the per-run copy of the
//! device-local skills native discovery also sees. A skill's identity is the
//! library's revision plus its dirty flag.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use orbyn_contracts::{SkillDelivery, SkillPackStatus, SkillProfile, SkillSummary};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{CoreError, Result};
use crate::project::workspace::{Workspace, native_skills_available};
use crate::redaction::Redactor;
use crate::store::Store;
use crate::tools::local_skills::{LocalSkill, LocalSkillWrite, LocalSkills};
use crate::util::canonicalize;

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
}

#[derive(Deserialize)]
struct Catalog {
    skills: Vec<CatalogSkill>,
}

#[derive(Deserialize)]
struct CatalogSkill {
    name: String,
    category: String,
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
        Self {
            store,
            workspace,
            local,
        }
    }

    pub fn catalog(&self) -> Result<Vec<LibrarySkill>> {
        let root = match self.workspace.root() {
            Ok(root) => root,
            Err(CoreError::WorkspaceRequired) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let skills = root.join("skills");
        let catalog: Catalog =
            serde_json::from_slice(&std::fs::read(skills.join("catalog.json"))?)?;
        Ok(catalog
            .skills
            .into_iter()
            .filter_map(|entry| {
                let text =
                    std::fs::read_to_string(skills.join(&entry.name).join("SKILL.md")).ok()?;
                let (name, description) = parse_frontmatter(&text)?;
                (name == entry.name).then_some(LibrarySkill {
                    name,
                    category: entry.category,
                    description,
                })
            })
            .collect())
    }

    pub async fn status(&self) -> Result<SkillPackStatus> {
        let Ok(root) = self.workspace.root() else {
            return Ok(SkillPackStatus {
                version: String::new(),
                digest: String::new(),
                signature_valid: false,
                source: None,
                skills: Vec::new(),
            });
        };
        let (revision, dirty) = self.workspace.identity().await?;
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
                let mut profile = self
                    .store
                    .profile(id)?
                    .ok_or_else(|| CoreError::NotFound("skill profile".into()))?;
                // Saved profiles may outlive a library refresh. Preserve the user's
                // ordering and never resurrect a removed name via a local skill.
                let catalog = self.catalog()?;
                profile
                    .skills
                    .retain(|name| catalog.iter().any(|entry| entry.name == *name));
                Ok(profile.skills)
            }
        }
    }

    pub fn route(&self, supported: &[SkillDelivery], profile: Option<&str>) -> Result<SkillRoute> {
        let root = self.workspace.root()?;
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
        let library: BTreeSet<String> = self
            .catalog()?
            .into_iter()
            .map(|skill| skill.name)
            .collect();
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
        // A name the library holds is the library's: when the default selection leaves it out (a specialist
        // category), a local skill of that name must not switch it back on, because `skill_load` serves the library copy.
        let library: BTreeSet<String> = self
            .catalog()?
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        match self.local.list() {
            Ok(skills) => {
                let local: Vec<String> = skills
                    .into_iter()
                    .map(|skill| skill.name)
                    .filter(|name| !names.contains(name) && !library.contains(name))
                    .collect();
                names.extend(local);
            }
            Err(error) => {
                tracing::warn!(%error, "the skills-local area could not be read; serving the library selection");
            }
        }
        Ok(names)
    }

    /// Writes a skill an approved Crew proposal stores in `skills-local`. This is the
    /// area's one writer; the Crew proposals service calls it when a person approves and
    /// maps its `Refused` errors to its own answer. A name the shared library holds is
    /// reserved, so a local skill never shadows one in `skill_load`.
    pub fn write_local_skill(&self, write: LocalSkillWrite) -> Result<LocalSkill> {
        let reserved: Vec<String> = self
            .catalog()?
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        self.local.write(write, &reserved)
    }

    /// Whether `skills-local` holds a readable skill of this name, so a lesson that became a skill can leave the
    /// brief while that skill exists and return when its folder is removed. Reads the device only.
    pub fn local_skill_exists(&self, name: &str) -> bool {
        self.local.contains(name)
    }

    pub fn search(&self, query: &str, allowed: &[String]) -> Result<Vec<Value>> {
        let terms: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let catalog = self.catalog()?;
        // The shared library wins a name it holds: a local skill of the same name is not
        // listed a second time and is never the one an engine reads. A damaged local area
        // never fails the search: it is logged and the library results are returned.
        let local: Vec<LocalSkill> = match self.local.list() {
            Ok(skills) => skills
                .into_iter()
                .filter(|skill| allowed.contains(&skill.name))
                .filter(|skill| !catalog.iter().any(|library| library.name == skill.name))
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "the skills-local area could not be read; searching the library only");
                Vec::new()
            }
        };
        let mut found: Vec<Value> = catalog
            .iter()
            .filter(|skill| allowed.contains(&skill.name))
            .filter(|skill| {
                let text = format!("{} {}", skill.name, skill.description).to_lowercase();
                terms.iter().all(|term| text.contains(term))
            })
            .map(|skill| json!({ "name": skill.name, "description": skill.description }))
            .collect();
        found.extend(
            local
                .into_iter()
                .filter(|skill| {
                    let text = format!("{} {}", skill.name, skill.description).to_lowercase();
                    terms.iter().all(|term| text.contains(term))
                })
                .map(|skill| json!({ "name": skill.name, "description": skill.description })),
        );
        Ok(found)
    }

    /// Record only bytes actually served through the authenticated MCP binding.
    /// Native discovery and search have no such proof.
    pub(super) async fn load_for_run(
        &self,
        scope: &crate::governance::approvals::RunScope,
        name: &str,
        file: Option<&str>,
        allowed: &[String],
    ) -> Result<String> {
        if self.store.run(&scope.run_id)?.thread_id != scope.thread_id {
            return Err(CoreError::RunClosed);
        }
        let before = self.workspace.identity().await.ok();
        let (text, source) = self.read_skill(name, file, allowed)?;
        let revision = match before {
            Some((rev, false))
                if source == "library"
                    && self.workspace.identity().await.ok() == Some((rev.clone(), false))
                    && matches!(rev.len(), 40 | 64)
                    && rev.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                Some(rev)
            }
            _ => None,
        };
        self.store.append_run_event(&scope.run_id, &orbyn_contracts::AgUiEvent::Custom {
            name: if super::mcp::complete_skill(file, &text) {
                "skill.loaded".into()
            } else {
                "skill.partial".into()
            },
            value: json!({"skill_id": name, "source": source,
                "digest": crate::util::sha256_hex(super::mcp::capped(&text).as_bytes()), "library_revision": revision}),
        })?;
        Ok(text)
    }

    /// Reads an allowed file without attributing it to an engine run.
    pub fn load(&self, name: &str, file: Option<&str>, allowed: &[String]) -> Result<String> {
        self.read_skill(name, file, allowed).map(|(text, _)| text)
    }

    /// Reads a file of an allowed skill. The resolved path must stay inside that
    /// skill's folder, so neither `..` nor a symlink can reach anything else. A name the
    /// shared library holds is read from the library; a local skill is only read when the
    /// library does not hold that name.
    fn read_skill(
        &self,
        name: &str,
        file: Option<&str>,
        allowed: &[String],
    ) -> Result<(String, &'static str)> {
        if !allowed.iter().any(|skill| skill == name)
            || name.is_empty()
            || name == "."
            || name == ".."
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return Err(CoreError::NotFound(format!("skill {name}")));
        }
        let relative = Path::new(file.unwrap_or("SKILL.md"));
        if !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(CoreError::NotFound("skill file".into()));
        }
        let library_holds = self.catalog()?.iter().any(|skill| skill.name == name);
        if !library_holds && self.local.contains(name) {
            return self.local.read(name, file).map(|text| (text, "device"));
        }
        let root = canonicalize(&self.workspace.root()?.join("skills").join(name))
            .map_err(|_| CoreError::NotFound(format!("skill {name}")))?;
        let path = canonicalize(&root.join(relative))
            .map_err(|_| CoreError::NotFound("skill file".into()))?;
        if !path.starts_with(&root) {
            return Err(CoreError::NotFound("skill file".into()));
        }
        Ok((crate::crew::skills::read_bounded(&path)?, "library"))
    }
}

#[cfg(test)]
mod tests;
