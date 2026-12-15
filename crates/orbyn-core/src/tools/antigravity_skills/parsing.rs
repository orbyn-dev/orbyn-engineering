//! Config, plugin manifest, and SKILL.md frontmatter parsing for Antigravity skills.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{AntigravitySkillsError, MAX_SKILL_BYTES};

const CHUNK_BYTES: usize = 1024;
const AGENT_PLUGINS_SCHEMA: &str = "https://agent-plugins.org/schemas/";
const PLUGIN_MANIFESTS: &[&[&str]] = &[
    &[".antigravity-plugin", "plugin.json"],
    &[".gemini-plugin", "plugin.json"],
    &["plugin.json"],
];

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
pub(super) struct PluginPref {
    pub(super) enabled: Option<bool>,
}

pub(super) fn read_plugin_prefs(
    path: &Path,
) -> Result<BTreeMap<String, PluginPref>, AntigravitySkillsError> {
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

pub(super) fn read_plugin_manifest(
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

pub(super) fn resolve_config_path(raw: &str, base_dir: &Path, home: Option<&Path>) -> PathBuf {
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

pub(super) fn read_frontmatter(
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

pub(super) fn parse_skill_frontmatter(contents: &str, file_name: &str) -> Option<(String, String)> {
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

pub(super) fn escaped_sort_key(name: &str) -> String {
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
