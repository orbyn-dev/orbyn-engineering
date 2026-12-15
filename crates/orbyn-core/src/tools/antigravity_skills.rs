//! Antigravity's own skills, `skills.json`, enabled plugins, and builtin skills.
//! Reads only to offer skill names in the composer; nothing is copied, run, or written.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::util::canonicalize;

pub const ANTIGRAVITY_BUILTIN_SKILL_SCOPE: &str = "system";
const MAX_SKILL_BYTES: usize = 1_000_000;
const MAX_SCAN_BYTES: usize = 8_000_000;
const MAX_SCAN_ENTRIES: usize = 10_000;
const MAX_INHERIT_DEPTH: usize = 10;
const CHUNK_BYTES: usize = 1024;
const AGENT_PLUGINS_SCHEMA: &str = "https://agent-plugins.org/schemas/";
const PLUGIN_MANIFESTS: &[&[&str]] = &[
    &[".antigravity-plugin", "plugin.json"],
    &[".gemini-plugin", "plugin.json"],
    &["plugin.json"],
];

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

#[derive(Deserialize)]
struct PluginManifest {
    #[serde(rename = "$schema")]
    schema: Option<serde_json::Value>,
    disabled: Option<bool>,
    skills: Option<PluginSkills>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PluginSkills {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct PluginsConfig {
    plugins: Option<BTreeMap<String, PluginPref>>,
}

#[derive(Deserialize)]
struct PluginPref {
    enabled: Option<bool>,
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

fn read_plugin_prefs(path: &Path) -> Result<BTreeMap<String, PluginPref>, AntigravitySkillsError> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(BTreeMap::new());
    };
    if !meta.is_file() {
        return Ok(BTreeMap::new());
    }
    if meta.len() > MAX_SKILL_BYTES as u64 {
        return Err(AntigravitySkillsError::ScanBudgetExhausted);
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Ok(BTreeMap::new());
    };
    Ok(serde_json::from_str::<PluginsConfig>(&raw)
        .ok()
        .and_then(|c| c.plugins)
        .unwrap_or_default())
}

fn read_plugin_manifest(
    plugin_dir: &Path,
    enabled: Option<bool>,
    budget_bytes: &mut usize,
) -> Result<Option<Vec<PathBuf>>, AntigravitySkillsError> {
    for segments in PLUGIN_MANIFESTS {
        let path = segments
            .iter()
            .fold(plugin_dir.to_path_buf(), |acc, s| acc.join(s));
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if meta.len() > MAX_SKILL_BYTES.min(*budget_bytes) as u64 {
            return Err(AntigravitySkillsError::ScanBudgetExhausted);
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return Ok(None);
        };
        *budget_bytes = budget_bytes.saturating_sub(raw.len());
        let Ok(manifest) =
            serde_json::from_str::<PluginManifest>(raw.strip_prefix('\u{feff}').unwrap_or(&raw))
        else {
            return Ok(None);
        };
        if manifest.disabled == Some(true) && enabled != Some(true) {
            return Ok(None);
        }
        if manifest
            .schema
            .as_ref()
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.starts_with(AGENT_PLUGINS_SCHEMA))
        {
            return Ok(Some(Vec::new()));
        }
        let paths = match manifest.skills {
            Some(PluginSkills::One(s)) => vec![plugin_dir.join(s)],
            Some(PluginSkills::Many(list)) => {
                list.into_iter().map(|s| plugin_dir.join(s)).collect()
            }
            None => Vec::new(),
        };
        return Ok(Some(paths));
    }
    Ok(None)
}

fn resolve_config_path(raw: &str, base_dir: &Path, home: Option<&Path>) -> PathBuf {
    if let Some(h) = home {
        if raw == "~" {
            return h.to_path_buf();
        }
        if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
            return h.join(rest);
        }
    }
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

fn read_frontmatter(
    path: &Path,
    budget_bytes: &mut usize,
) -> Result<Option<String>, AntigravitySkillsError> {
    let Ok(mut file) = File::open(path) else {
        return Ok(None);
    };
    let limit = MAX_SKILL_BYTES.min(*budget_bytes);
    let (mut buf, mut chunk, mut dashes, mut markers, mut end_offset) =
        (Vec::new(), [0u8; CHUNK_BYTES], 0u8, 0u8, None);
    while buf.len() <= limit {
        let to_read = (limit + 1 - buf.len()).min(CHUNK_BYTES);
        if to_read == 0 {
            break;
        }
        let Ok(n) = file.read(&mut chunk[..to_read]) else {
            return Ok(None);
        };
        if n == 0 {
            break;
        }
        for &b in &chunk[..n] {
            buf.push(b);
            dashes = if b == b'-' {
                dashes.saturating_add(1)
            } else {
                0
            };
            if dashes == 3 {
                dashes = 0;
                markers += 1;
                if markers == 2 {
                    end_offset = Some(buf.len());
                    break;
                }
            }
        }
        if end_offset.is_some() {
            break;
        }
    }
    *budget_bytes = budget_bytes.saturating_sub(buf.len());
    if end_offset.unwrap_or(buf.len()) > limit {
        return Err(AntigravitySkillsError::ScanBudgetExhausted);
    }
    Ok(end_offset.and_then(|end| String::from_utf8(buf[..end].to_vec()).ok()))
}

fn parse_skill_frontmatter(contents: &str, file_name: &str) -> Option<(String, String)> {
    let start = contents.find("---")?;
    let rest = &contents[start + 3..];
    let end = rest.find("---")?;
    let (mut name, mut desc) = (None, None);
    for line in rest[..end].trim().lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let val = unquote_scalar(v);
        match k.trim() {
            "name" => name = Some(val),
            "description" => desc = Some(val.trim().to_owned()),
            _ => {}
        }
    }
    let final_name = match name {
        Some(n) if !n.is_empty() => n,
        _ => file_name.strip_suffix(".md")?.to_owned(),
    };
    (!final_name.is_empty() && final_name == final_name.trim())
        .then(|| (final_name, desc.unwrap_or_default()))
}

fn unquote_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    for q in ['"', '\''] {
        if let Some(inner) = trimmed.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
            return inner.to_owned();
        }
    }
    raw.strip_prefix(' ').unwrap_or(raw).to_owned()
}

fn escaped_sort_key(name: &str) -> String {
    name.bytes()
        .fold(String::with_capacity(name.len()), |mut out, b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
            out
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn write_skill(dir: &Path, body: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join("SKILL.md");
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn discovers_roots_plugins_configs_and_blocks_escapes() {
        let tmp = TempDir::new();
        let (cwd, home, profile, outside) = (
            tmp.path().join("w"),
            tmp.path().join("h"),
            tmp.path().join("p"),
            tmp.path().join("o"),
        );
        std::fs::create_dir_all(&cwd).unwrap();
        write_skill(
            &home.join(".gemini/config/skills/cfg"),
            "---\nname: cfg\ndescription: A: B\n---\n",
        );
        write_skill(&cwd.join(".gemini/skills/proj"), "---\nname: proj\n---\n");
        write_skill(
            &home.join(".gemini/antigravity-cli/skills/cli"),
            "---\nname: cli\n---\n",
        );
        write_skill(
            &cwd.join(".agents/skills/agent-s"),
            "---\nname: agent-s\n---\n",
        );
        write_skill(
            &cwd.join(".agents/skills"),
            "---\nname: root-ignored\n---\n",
        );
        write_skill(
            &profile.join("antigravity-acp/builtin/skills/sys"),
            "---\nname: sys\n---\n",
        );

        let plugins = profile.join("config/plugins");
        write_skill(&plugins.join("demo/skills/d1"), "---\nname: d1\n---\n");
        write_skill(&plugins.join("demo/extra/d2"), "---\nname: d2\n---\n");
        write_skill(&plugins.join("off/skills/o1"), "---\nname: o1\n---\n");
        write_skill(&plugins.join("re_on/skills/r1"), "---\nname: r1\n---\n");
        std::fs::create_dir_all(plugins.join("demo/.antigravity-plugin")).unwrap();
        std::fs::write(
            plugins.join("demo/.antigravity-plugin/plugin.json"),
            r#"{"skills":["./extra","../o"]}"#,
        )
        .unwrap();
        std::fs::write(plugins.join("off/plugin.json"), r#"{"disabled":true}"#).unwrap();
        std::fs::create_dir_all(plugins.join("re_on/.gemini-plugin")).unwrap();
        std::fs::write(
            plugins.join("re_on/.gemini-plugin/plugin.json"),
            r#"{"disabled":true}"#,
        )
        .unwrap();
        std::fs::write(
            profile.join("config/config.json"),
            r#"{"plugins":{"re_on":{"enabled":true}}}"#,
        )
        .unwrap();
        write_skill(&outside.join("escaped"), "---\nname: escaped\n---\n");

        std::fs::create_dir_all(home.join(".gemini/config")).unwrap();
        write_skill(&home.join("shared/s1"), "---\nname: s1\n---\n");
        write_skill(&home.join("shared/skip"), "---\nname: skip\n---\n");
        std::fs::write(
            home.join("inh.json"),
            r#"{"entries":[{"path":"~/shared","exclude":["skip"]}]}"#,
        )
        .unwrap();
        std::fs::write(
            home.join(".gemini/config/skills.json"),
            format!(
                r#"{{"inherits":[{{"path":"{}"}}]}}"#,
                home.join("inh.json").display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("escaped"), cwd.join(".agents/skills/escaped"))
            .unwrap();

        let names = |trusted| {
            discover(&cwd, Some(&home), &profile, trusted, true)
                .into_iter()
                .map(|s| s.display_name.unwrap_or(s.name))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(true),
            [
                "agent-s", "cfg", "cli", "demo:d1", "demo:d2", "proj", "re_on:r1", "s1", "sys"
            ]
        );
        assert_eq!(
            names(false),
            ["cfg", "cli", "demo:d1", "demo:d2", "re_on:r1", "s1", "sys"]
        );
    }

    #[test]
    fn enforces_max_skill_bytes_and_inherit_depth() {
        let tmp = TempDir::new();
        let (cwd, profile) = (tmp.path().join("w"), tmp.path().join("p"));
        let dir = cwd.join(".agents/skills/big");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!(
                "---\nname: big\ndescription: {}\n---\n",
                "x".repeat(MAX_SKILL_BYTES)
            ),
        )
        .unwrap();
        assert_eq!(
            discover_checked(&cwd, None, &profile, true, true),
            Err(AntigravitySkillsError::ScanBudgetExhausted)
        );
    }
}
