//! Antigravity's own skills, `skills.json`, enabled plugins, and builtin skills.
//! Reads only to offer skill names in the composer; nothing is copied, run, or written.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::util::canonicalize;

mod parsing;
#[cfg(test)]
mod tests;

use parsing::{
    escaped_sort_key, parse_skill_frontmatter, read_frontmatter, read_plugin_manifest,
    read_plugin_prefs, resolve_config_path,
};

pub const ANTIGRAVITY_BUILTIN_SKILL_SCOPE: &str = "system";
pub(super) const MAX_SKILL_BYTES: usize = 1_000_000;
const MAX_SCAN_BYTES: usize = 8_000_000;
const MAX_SCAN_ENTRIES: usize = 10_000;
const MAX_INHERIT_DEPTH: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravitySkill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub scope: String,
    pub display_name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AntigravitySkillsError {
    ScanBudgetExhausted,
}

#[derive(Clone, Default)]
struct Filter {
    include_groups: Vec<Vec<String>>,
    exclude_names: Vec<String>,
}

impl Filter {
    fn matches(&self, entry: &str) -> bool {
        self.include_groups
            .iter()
            .all(|g| g.iter().any(|i| i == entry))
            && !self.exclude_names.iter().any(|i| i == entry)
    }

    fn narrow(&self, entry: &SkillConfigEntry) -> Self {
        let mut next = self.clone();
        if let Some(inc) = entry.include_only.as_ref().filter(|v| !v.is_empty()) {
            next.include_groups.push(inc.clone());
        }
        if let Some(exc) = entry.exclude.as_ref().filter(|v| !v.is_empty()) {
            next.exclude_names.extend(exc.iter().cloned());
        }
        next
    }
}

#[derive(Deserialize)]
struct SkillsConfigFile {
    inherits: Option<Vec<SkillConfigEntry>>,
    entries: Option<Vec<SkillConfigEntry>>,
}

#[derive(Deserialize)]
struct SkillConfigEntry {
    path: String,
    include_only: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanMode {
    Directory,
    AgentRoot,
    Child,
    Manifest,
}

pub fn discover(
    cwd: &Path,
    user_home: Option<&Path>,
    profile_dir: &Path,
    trusted: bool,
    expands_home: bool,
) -> Vec<AntigravitySkill> {
    discover_checked(cwd, user_home, profile_dir, trusted, expands_home).unwrap_or_default()
}

pub fn discover_checked(
    cwd: &Path,
    user_home: Option<&Path>,
    profile_dir: &Path,
    trusted: bool,
    expands_home: bool,
) -> Result<Vec<AntigravitySkill>, AntigravitySkillsError> {
    let mut scanner = Scanner {
        bytes: MAX_SCAN_BYTES,
        entries: MAX_SCAN_ENTRIES,
        skills: BTreeMap::new(),
    };
    let checkout_bound = trusted.then(|| canonicalize(cwd).ok()).flatten();
    let home_gemini = user_home.map(|h| h.join(".gemini"));
    let cfg_root = user_skill_root(
        &profile_dir.join("config/skills"),
        home_gemini.as_ref().map(|g| g.join("config/skills")),
    );
    let cli_root = user_skill_root(
        &profile_dir.join("antigravity-cli/skills"),
        home_gemini
            .as_ref()
            .map(|g| g.join("antigravity-cli/skills")),
    );

    let mut roots = Vec::new();
    if let Some(dir) = cfg_root {
        roots.push((dir, "user", ScanMode::Directory, None));
    }
    if let Some(b) = checkout_bound.as_deref() {
        roots.push((
            cwd.join(".gemini/skills"),
            "project",
            ScanMode::Directory,
            Some(b),
        ));
    }
    if let Some(dir) = cli_root {
        roots.push((dir, "user", ScanMode::Directory, None));
    }
    if let Some(b) = checkout_bound.as_deref() {
        roots.push((
            cwd.join(".agents/skills"),
            "project",
            ScanMode::AgentRoot,
            Some(b),
        ));
        roots.push((
            cwd.join(".agent/skills"),
            "project",
            ScanMode::AgentRoot,
            Some(b),
        ));
    }
    for (dir, scope, mode, bound) in roots {
        scanner.scan_dir(&dir, scope, mode, &Filter::default(), None, bound)?;
    }

    let mut configs = Vec::new();
    if let Some(b) = checkout_bound.as_deref() {
        configs.push((
            cwd.join(".agents/skills.json"),
            cwd.to_path_buf(),
            None,
            "project",
            Some(b),
        ));
        configs.push((
            cwd.join(".agent/skills.json"),
            cwd.to_path_buf(),
            None,
            "project",
            Some(b),
        ));
    }
    configs.push((
        profile_dir.join("config/skills.json"),
        profile_dir.join("config"),
        expands_home.then_some(user_home).flatten(),
        "user",
        None,
    ));
    if let Some(gemini) = &home_gemini {
        configs.push((
            gemini.join("config/skills.json"),
            gemini.join("config"),
            expands_home.then_some(user_home).flatten(),
            "user",
            None,
        ));
    }
    for (path, base, home, scope, bound) in configs {
        scanner.scan_config(
            &path,
            &base,
            home,
            scope,
            &Filter::default(),
            &mut BTreeSet::new(),
            0,
            bound,
        )?;
    }
    scanner.scan_plugins(profile_dir)?;
    let _ = scanner.scan_dir(
        &profile_dir.join("antigravity-acp/builtin/skills"),
        ANTIGRAVITY_BUILTIN_SKILL_SCOPE,
        ScanMode::Directory,
        &Filter::default(),
        None,
        None,
    );
    Ok(scanner.skills.into_values().collect())
}

fn user_skill_root(profile: &Path, global: Option<PathBuf>) -> Option<PathBuf> {
    let real_nonempty = std::fs::symlink_metadata(profile)
        .ok()
        .is_some_and(|m| m.is_dir())
        && std::fs::read_dir(profile)
            .ok()
            .and_then(|mut r| r.next())
            .is_some();
    if real_nonempty {
        Some(profile.to_path_buf())
    } else {
        global
    }
}

struct Scanner {
    bytes: usize,
    entries: usize,
    skills: BTreeMap<String, AntigravitySkill>,
}

impl Scanner {
    fn add_skill(
        &mut self,
        skill_path: &Path,
        scope: &str,
        plugin: Option<&str>,
    ) -> Result<(), AntigravitySkillsError> {
        let Some(file_name) = skill_path.file_name().and_then(|n| n.to_str()) else {
            return Ok(());
        };
        if !file_name.eq_ignore_ascii_case("skill.md") || !file_name.ends_with(".md") {
            return Ok(());
        }
        let Some(front) = read_frontmatter(skill_path, &mut self.bytes)? else {
            return Ok(());
        };
        let Some((name, description)) = parse_skill_frontmatter(&front, file_name) else {
            return Ok(());
        };
        if self.skills.contains_key(&name) {
            return Ok(());
        }
        self.skills.insert(
            name.clone(),
            AntigravitySkill {
                name: name.clone(),
                description,
                path: skill_path.to_path_buf(),
                scope: scope.to_owned(),
                display_name: plugin.map(|p| format!("{p}:{name}")),
            },
        );
        Ok(())
    }

    fn scan_dir(
        &mut self,
        dir: &Path,
        scope: &str,
        mode: ScanMode,
        filter: &Filter,
        plugin: Option<&str>,
        bound: Option<&Path>,
    ) -> Result<(), AntigravitySkillsError> {
        let Ok(canon) = canonicalize(dir) else {
            return Ok(());
        };
        if bound.is_some_and(|b| !canon.starts_with(b)) {
            return Ok(());
        }
        if canon.is_file() && mode == ScanMode::Manifest {
            if self.entries == 0 {
                return Err(AntigravitySkillsError::ScanBudgetExhausted);
            }
            self.entries -= 1;
            let parent = dir
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("");
            if filter.matches(parent) {
                self.add_skill(&canon, scope, plugin)?;
            }
            return Ok(());
        }
        if !canon.is_dir() {
            return Ok(());
        }
        let Ok(rd) = std::fs::read_dir(&canon) else {
            return Ok(());
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        if entries.len() > self.entries {
            return Err(AntigravitySkillsError::ScanBudgetExhausted);
        }
        self.entries -= entries.len();
        entries.sort_by_key(|e| e.file_name());

        if mode != ScanMode::AgentRoot
            && let Some(skill_entry) = entries.iter().find(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case("skill.md"))
            })
        {
            let dir_name = dir
                .file_name()
                .or_else(|| canon.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("");
            if filter.matches(dir_name)
                && let Ok(canon_file) = canonicalize(&canon.join(skill_entry.file_name()))
                && canon_file.starts_with(&canon)
                && canon_file.is_file()
            {
                self.add_skill(&canon_file, scope, plugin)?;
            }
            return Ok(());
        }
        if mode != ScanMode::Child {
            let mut dirs: Vec<_> = entries
                .into_iter()
                .filter_map(|e| {
                    let name = e.file_name().to_str()?.to_owned();
                    let p = e.path();
                    if p.is_file()
                        && std::fs::symlink_metadata(&p)
                            .ok()
                            .is_some_and(|m| m.is_file())
                    {
                        return None;
                    }
                    filter
                        .matches(&name)
                        .then_some((escaped_sort_key(&name), p))
                })
                .collect();
            dirs.sort_by(|a, b| a.0.cmp(&b.0));
            for (_, child) in dirs {
                self.scan_dir(
                    &child,
                    scope,
                    ScanMode::Child,
                    &Filter::default(),
                    plugin,
                    Some(bound.unwrap_or(&canon)),
                )?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_config(
        &mut self,
        config_path: &Path,
        base_dir: &Path,
        home: Option<&Path>,
        scope: &str,
        filter: &Filter,
        visited: &mut BTreeSet<PathBuf>,
        depth: usize,
        bound: Option<&Path>,
    ) -> Result<(), AntigravitySkillsError> {
        if depth > MAX_INHERIT_DEPTH {
            return Ok(());
        }
        let Ok(canon) = canonicalize(config_path) else {
            return Ok(());
        };
        if bound.is_some_and(|b| !canon.starts_with(b))
            || !canon.is_file()
            || !visited.insert(canon.clone())
        {
            return Ok(());
        }
        let Ok(meta) = std::fs::metadata(&canon) else {
            return Ok(());
        };
        if meta.len() > MAX_SKILL_BYTES.min(self.bytes) as u64 {
            return Err(AntigravitySkillsError::ScanBudgetExhausted);
        }
        let Ok(raw) = std::fs::read_to_string(&canon) else {
            return Ok(());
        };
        self.bytes = self.bytes.saturating_sub(raw.len());
        let Ok(cfg) = serde_json::from_str::<SkillsConfigFile>(&raw) else {
            return Ok(());
        };
        for inh in cfg.inherits.unwrap_or_default() {
            let next = resolve_config_path(&inh.path, base_dir, home);
            let next_base = next.parent().unwrap_or(base_dir).to_path_buf();
            self.scan_config(
                &next,
                &next_base,
                home,
                scope,
                &filter.narrow(&inh),
                visited,
                depth + 1,
                bound,
            )?;
        }
        for entry in cfg.entries.unwrap_or_default() {
            let dir = resolve_config_path(&entry.path, base_dir, home);
            self.scan_dir(
                &dir,
                scope,
                ScanMode::Manifest,
                &filter.narrow(&entry),
                None,
                bound,
            )?;
        }
        Ok(())
    }

    fn scan_plugins(&mut self, profile_dir: &Path) -> Result<(), AntigravitySkillsError> {
        let plugins_dir = profile_dir.join("config/plugins");
        let Ok(rd) = std::fs::read_dir(&plugins_dir) else {
            return Ok(());
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        if entries.is_empty() {
            return Ok(());
        }
        entries.sort_by_key(|e| e.file_name());
        let prefs = read_plugin_prefs(&profile_dir.join("config/config.json"))?;
        for entry in entries {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let enabled = prefs.get(&name).and_then(|p| p.enabled);
            if enabled == Some(false) {
                continue;
            }
            let Ok(canon_plugin) = canonicalize(&entry.path()) else {
                continue;
            };
            if !canon_plugin.is_dir() {
                continue;
            }
            let Some(extra) = read_plugin_manifest(&canon_plugin, enabled, &mut self.bytes)? else {
                continue;
            };
            self.scan_dir(
                &canon_plugin.join("skills"),
                "user",
                ScanMode::Directory,
                &Filter::default(),
                Some(&name),
                Some(&canon_plugin),
            )?;
            for skill_path in extra {
                self.scan_dir(
                    &skill_path,
                    "user",
                    ScanMode::Manifest,
                    &Filter::default(),
                    Some(&name),
                    Some(&canon_plugin),
                )?;
            }
        }
        Ok(())
    }
}
