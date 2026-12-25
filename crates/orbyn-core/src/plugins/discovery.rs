//! Read-only bounded discovery of external/installed plugins and connectors.

use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use orbyn_contracts::{PluginDescriptor, PluginGroup};
use serde::Deserialize;
use serde_json::Value;

use crate::agents::antigravity::profile::{DEFAULT_INSTANCE_ID, resolve_instance_dirs};
use crate::app::Core;
use crate::issues::display_name;
use crate::store::{TrackerConnection, tracker_name, tracker_of};
use crate::tools::claude_skills::expand_home_with;
use crate::util::canonicalize;

const MAX_FILE_BYTES: usize = 1_000_000;
const MAX_SCAN_BYTES: usize = 8_000_000;
const MAX_SCAN_ENTRIES: usize = 1_000;

const ANTIGRAVITY_MANIFESTS: &[&[&str]] = &[
    &[".antigravity-plugin", "plugin.json"],
    &[".gemini-plugin", "plugin.json"],
    &["plugin.json"],
];
const CLAUDE_MANIFESTS: &[&[&str]] = &[&[".claude-plugin", "plugin.json"], &["plugin.json"]];

#[derive(Clone, Copy)]
struct KindMeta(&'static str, &'static str, &'static str);

const ANTIGRAVITY_KIND: KindMeta = KindMeta("antigravity", "Antigravity", "#/skills");
const CLAUDE_KIND: KindMeta = KindMeta("claude", "Claude", "#/skills");
const MCP_KIND: KindMeta = KindMeta("mcp", "MCP", "#/plugins/mcp");
const CONNECTOR_KIND: KindMeta = KindMeta("connector", "Connector", "#/plugins/connectors");

#[derive(Deserialize)]
struct ManifestMeta {
    name: Option<String>,
    description: Option<String>,
    disabled: Option<bool>,
}

type PluginCacheKey = (Option<PathBuf>, Option<PathBuf>);
static PLUGIN_CACHE: super::cache::SwrCache<PluginCacheKey, BTreeMap<String, PluginDescriptor>> =
    super::cache::SwrCache::new(Duration::from_secs(30), 16);

fn root_stamps((profile, home): &PluginCacheKey) -> Vec<Option<super::cache::PathStamp>> {
    let p_paths = profile
        .iter()
        .flat_map(|p| [p.join("config/config.json"), p.join("config/plugins")]);
    let h_paths = home.iter().flat_map(|h| {
        [
            ".gemini/config/config.json",
            ".gemini/config/plugins",
            ".claude/settings.json",
            ".claude/plugins",
            ".claude/plugins/installed_plugins.json",
            ".claude.json",
            ".codex/config.toml",
        ]
        .map(|rel| h.join(rel))
    });
    super::cache::mtimes(p_paths.chain(h_paths))
}

fn scan_fs((profile, home): &PluginCacheKey) -> BTreeMap<String, PluginDescriptor> {
    let mut budget = MAX_SCAN_BYTES;
    let mut found = BTreeMap::new();
    if let Some(p) = profile {
        discover_antigravity_dir(&p.join("config"), &mut budget, &mut found);
    }
    if let Some(h) = home {
        discover_antigravity_dir(&h.join(".gemini/config"), &mut budget, &mut found);
        discover_claude_plugins(h, &mut budget, &mut found);
        discover_claude_mcp_servers(h, &mut budget, &mut found);
        discover_codex_mcp_servers(h, &mut budget, &mut found);
    }
    found
}

pub(super) fn invalidate_cache() {
    PLUGIN_CACHE.invalidate();
}

/// Discovers installed external plugins and configured issue tracker connectors for [`Core`].
pub(super) fn discover_installed_plugins(core: &Core) -> Vec<PluginDescriptor> {
    let profile_dir = resolve_instance_dirs(&core.config.data_dir, DEFAULT_INSTANCE_ID).profile;
    let mut found = PLUGIN_CACHE.get_or_scan(
        (Some(profile_dir), production_user_home()),
        root_stamps,
        scan_fs,
    );
    discover_connectors(&collect_connector_trackers(core), &mut found);
    found.into_values().collect()
}

#[cfg(not(test))]
fn production_user_home() -> Option<PathBuf> {
    crate::util::home_dir().filter(|home| !home.as_os_str().is_empty())
}
#[cfg(test)]
fn production_user_home() -> Option<PathBuf> {
    None
}

fn collect_connector_trackers(core: &Core) -> Vec<TrackerConnection> {
    let mut trackers = core.store.tracker_connections().unwrap_or_default();
    let mut seen: HashSet<_> = trackers.iter().map(|conn| conn.tracker).collect();
    if let Ok(mut stmt) = core.store.reader().prepare(
        "SELECT pit.tracker, pit.scope FROM project_issue_trackers pit \
         JOIN projects p ON p.id = pit.project_id WHERE p.scratch = 0 \
         ORDER BY p.created_at DESC, pit.project_id",
    ) && let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) {
        for (tracker, scope) in rows.flatten() {
            if let Some(kind) = tracker_of(&tracker)
                && seen.insert(kind)
            {
                trackers.push(TrackerConnection {
                    tracker: kind,
                    host: None,
                    scopes: vec![scope],
                });
            }
        }
    }
    trackers
}

/// Deterministic, read-only discovery helper parameterized by explicit root directories.
#[cfg(test)]
pub(super) fn discover_from_roots(
    profile_dir: Option<&Path>,
    user_home: Option<&Path>,
    trackers: &[TrackerConnection],
) -> Vec<PluginDescriptor> {
    let mut found = scan_fs(&(
        profile_dir.map(Path::to_path_buf),
        user_home.map(Path::to_path_buf),
    ));
    discover_connectors(trackers, &mut found);
    found.into_values().collect()
}

fn insert_plugin(
    found: &mut BTreeMap<String, PluginDescriptor>,
    kind: KindMeta,
    slug: &str,
    name: String,
    description: String,
    enabled: bool,
) {
    if slug.is_empty() {
        return;
    }
    let id = format!("{}:{slug}", kind.0);
    found.entry(id.clone()).or_insert_with(|| PluginDescriptor {
        id,
        name,
        description,
        group: PluginGroup::Installed,
        beta: false,
        enabled,
        always_enableable: true,
        configurable: false,
        source: kind.0.to_owned(),
        status_badge: Some(kind.1.to_owned()),
        settings_route: Some(kind.2.to_owned()),
        availability: None,
        unavailable_reason: None,
    });
}

fn scan_manifest_subdirs(
    plugins_dir: &Path,
    manifests: &[&[&str]],
    kind: KindMeta,
    enabled_override: impl Fn(&str, &ManifestMeta) -> bool,
    budget: &mut usize,
    found: &mut BTreeMap<String, PluginDescriptor>,
) {
    let Ok(canon_root) = canonicalize(plugins_dir) else {
        return;
    };
    for entry in read_sorted_dir(&canon_root).into_iter().flatten() {
        let Some(dir_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let slug = slugify(&dir_name);
        let id = format!("{}:{slug}", kind.0);
        if slug.is_empty() || found.contains_key(&id) {
            continue;
        }
        let Ok(canon_entry) = canonicalize(&entry.path()) else {
            continue;
        };
        if !canon_entry.starts_with(&canon_root) || !canon_entry.is_dir() {
            continue;
        }
        let Some(manifest) = read_first_manifest(&canon_entry, &canon_entry, manifests, budget)
        else {
            continue;
        };
        let (name, description) = name_and_desc(Some(&manifest), &dir_name, kind.1);
        insert_plugin(
            found,
            kind,
            &slug,
            name,
            description,
            enabled_override(&dir_name, &manifest),
        );
    }
}

fn name_and_desc(manifest: Option<&ManifestMeta>, fallback: &str, badge: &str) -> (String, String) {
    fn clean(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|t| !t.is_empty())
    }
    let name = clean(manifest.and_then(|m| m.name.as_deref()))
        .unwrap_or(fallback)
        .to_owned();
    let description = clean(manifest.and_then(|m| m.description.as_deref()))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{badge} plugin {name}."));
    (name, description)
}

fn discover_antigravity_dir(
    config_dir: &Path,
    budget: &mut usize,
    found: &mut BTreeMap<String, PluginDescriptor>,
) {
    let prefs = read_bool_map(&config_dir.join("config.json"), "plugins", true, budget);
    scan_manifest_subdirs(
        &config_dir.join("plugins"),
        ANTIGRAVITY_MANIFESTS,
        ANTIGRAVITY_KIND,
        |dir_name, manifest| {
            prefs
                .get(dir_name)
                .copied()
                .unwrap_or(!manifest.disabled.unwrap_or(false))
        },
        budget,
        found,
    );
}

fn has_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

fn validate_claude_install_dir(
    raw_path: &str,
    home: &Path,
    canon_claude_dir: &Path,
) -> Option<PathBuf> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw = Path::new(trimmed);
    if has_parent_dir(raw) {
        return None;
    }
    let expanded = expand_home_with(raw, Some(home));
    if has_parent_dir(&expanded) || !expanded.is_absolute() {
        return None;
    }
    let canon_dir = canonicalize(&expanded).ok()?;
    if !canon_dir.is_dir() || !canon_dir.starts_with(canon_claude_dir) {
        return None;
    }
    Some(canon_dir)
}

fn discover_claude_plugins(
    home: &Path,
    budget: &mut usize,
    found: &mut BTreeMap<String, PluginDescriptor>,
) {
    let claude_dir = home.join(".claude");
    let Ok(canon_claude_dir) = canonicalize(&claude_dir) else {
        return;
    };
    let plugins_dir = canon_claude_dir.join("plugins");
    let enabled_map = read_bool_map(
        &canon_claude_dir.join("settings.json"),
        "enabledPlugins",
        false,
        budget,
    );

    for (key, value) in read_json_value(&plugins_dir.join("installed_plugins.json"), None, budget)
        .and_then(|parsed| parsed.get("plugins")?.as_object().cloned())
        .into_iter()
        .flatten()
    {
        let raw_slug = key.split('@').next().unwrap_or(&key).trim();
        let slug = slugify(raw_slug);
        if slug.is_empty() {
            continue;
        }
        let Some(raw_path) = value
            .as_array()
            .and_then(|list| list.first())
            .and_then(|item| item.get("installPath"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(canon_dir) = validate_claude_install_dir(raw_path, home, &canon_claude_dir) else {
            continue;
        };
        let manifest = read_first_manifest(&canon_dir, &canon_dir, CLAUDE_MANIFESTS, budget);
        let (name, description) = name_and_desc(manifest.as_ref(), raw_slug, "Claude");
        let enabled = enabled_map.get(&key).copied().unwrap_or(true);
        insert_plugin(found, CLAUDE_KIND, &slug, name, description, enabled);
    }

    scan_manifest_subdirs(
        &plugins_dir,
        CLAUDE_MANIFESTS,
        CLAUDE_KIND,
        |_, manifest| !manifest.disabled.unwrap_or(false),
        budget,
        found,
    );
}

fn discover_claude_mcp_servers(
    home: &Path,
    budget: &mut usize,
    found: &mut BTreeMap<String, PluginDescriptor>,
) {
    let Some(parsed) = read_json_value(&home.join(".claude.json"), None, budget) else {
        return;
    };
    for (server_name, config) in parsed
        .get("mcpServers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let slug = slugify(server_name);
        let enabled = !config
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        insert_plugin(
            found,
            MCP_KIND,
            &slug,
            server_name.clone(),
            "External MCP server configured in Claude.".to_owned(),
            enabled,
        );
    }
}

fn discover_codex_mcp_servers(
    home: &Path,
    budget: &mut usize,
    found: &mut BTreeMap<String, PluginDescriptor>,
) {
    let Some(raw) = read_bounded_string(&home.join(".codex/config.toml"), budget) else {
        return;
    };
    let mut current: Option<String> = None;
    let mut states: BTreeMap<String, bool> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = strip_toml_comment(line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(header) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current = header
                .trim()
                .strip_prefix("mcp_servers.")
                .and_then(parse_codex_mcp_section_name)
                .inspect(|name| {
                    states.entry(name.clone()).or_insert(true);
                });
            continue;
        }
        if let Some(server_name) = current.as_ref()
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "enabled"
            && let Ok(enabled) = value.trim().parse::<bool>()
        {
            states.insert(server_name.clone(), enabled);
        }
    }

    for (server_name, enabled) in states {
        let slug = slugify(&server_name);
        insert_plugin(
            found,
            MCP_KIND,
            &slug,
            server_name,
            "External MCP server configured in Codex.".to_owned(),
            enabled,
        );
    }
}

fn discover_connectors(
    trackers: &[TrackerConnection],
    found: &mut BTreeMap<String, PluginDescriptor>,
) {
    for conn in trackers {
        let slug = tracker_name(conn.tracker);
        let label = display_name(conn.tracker);
        let description = conn
            .host
            .as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map_or_else(
                || format!("{label} issue tracker connector."),
                |host| format!("{label} issue tracker connector ({host})."),
            );
        insert_plugin(
            found,
            CONNECTOR_KIND,
            slug,
            label.to_owned(),
            description,
            true,
        );
    }
}

fn read_json_value(path: &Path, allowed_root: Option<&Path>, budget: &mut usize) -> Option<Value> {
    let raw = match allowed_root {
        Some(root) => read_contained_string(path, root, budget)?,
        None => read_bounded_string(path, budget)?,
    };
    serde_json::from_str(raw.strip_prefix('\u{feff}').unwrap_or(&raw)).ok()
}

fn read_bool_map(
    path: &Path,
    key: &str,
    nested: bool,
    budget: &mut usize,
) -> BTreeMap<String, bool> {
    read_json_value(path, None, budget)
        .and_then(|val| val.get(key)?.as_object().cloned())
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| {
            let b = if nested {
                v.get("enabled")?.as_bool()
            } else {
                v.as_bool()
            };
            b.map(|enabled| (k, enabled))
        })
        .collect()
}

fn read_first_manifest(
    dir: &Path,
    allowed_root: &Path,
    candidates: &[&[&str]],
    budget: &mut usize,
) -> Option<ManifestMeta> {
    candidates.iter().find_map(|segments| {
        let path = segments
            .iter()
            .fold(dir.to_path_buf(), |acc, seg| acc.join(seg));
        serde_json::from_value(read_json_value(&path, Some(allowed_root), budget)?).ok()
    })
}

fn read_contained_string(path: &Path, allowed_root: &Path, budget: &mut usize) -> Option<String> {
    let canon_path = canonicalize(path).ok()?;
    if !canon_path.starts_with(allowed_root) || !canon_path.is_file() {
        return None;
    }
    read_bounded_string(&canon_path, budget)
}

fn read_bounded_string(path: &Path, budget: &mut usize) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES.min(*budget) as u64 {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    *budget = budget.saturating_sub(raw.len());
    Some(raw)
}

fn read_sorted_dir(dir: &Path) -> Option<Vec<std::fs::DirEntry>> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .take(MAX_SCAN_ENTRIES)
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    Some(entries)
}

fn strip_toml_comment(line: &str) -> &str {
    let (mut in_single, mut in_double, mut escaped) = (false, false, false);
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_codex_mcp_section_name(rest: &str) -> Option<String> {
    let rest = rest.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = rest.strip_prefix(quote) {
            let end = inner.find(quote)?;
            let name = inner[..end].trim();
            return (inner[end + 1..].trim().is_empty() && !name.is_empty())
                .then(|| name.to_owned());
        }
    }
    (!rest.is_empty() && !rest.contains('.')).then(|| rest.to_owned())
}

fn slugify(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches(['-', '_']).to_owned()
}
