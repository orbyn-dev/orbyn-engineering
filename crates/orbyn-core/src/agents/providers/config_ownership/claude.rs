//! Claude Code's own user settings: `$CLAUDE_CONFIG_DIR/settings.json` (or
//! `~/.claude/settings.json`), edited as strict JSON. JSON has no comments; every key Orbyn
//! does not manage is preserved untouched and never echoed by a read. Claude's managed
//! policy settings file, when present, locks the values it sets.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::ConfigManagedKey;

/// Keys Orbyn edits in Claude's user settings. Every other key is preserved.
pub(crate) const MANAGED: &[&str] = &["model"];
const MAX_VALUE: usize = 256;
/// Largest managed policy file Orbyn reads before treating its locks as unknown.
const MAX_POLICY_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) fn managed_keys() -> Vec<ConfigManagedKey> {
    vec![ConfigManagedKey {
        key: "model".to_owned(),
        label: "Model".to_owned(),
        allowed: Vec::new(),
        editable: true,
    }]
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub base: BTreeMap<String, String>,
    pub profile: BTreeMap<String, String>,
    pub preserved_fields: usize,
}

fn parse(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| {
        "Claude's settings file is not valid JSON. Fix it in Claude's own configuration, then recheck."
            .to_owned()
    })?;
    if !value.is_object() {
        return Err("Claude's settings file is not a JSON object.".to_owned());
    }
    Ok(value)
}

/// Reads `model` from the user settings bytes. Only the managed keys are returned.
pub(crate) fn snapshot(raw: &[u8]) -> Result<Snapshot, String> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| "Claude's settings file is not valid UTF-8 text.".to_owned())?;
    let value = parse(text)?;
    let object = value
        .as_object()
        .ok_or_else(|| "Claude's settings file is not a JSON object.".to_owned())?;
    let mut base = BTreeMap::new();
    for key in MANAGED {
        match object.get(*key) {
            None => {}
            Some(Value::String(text)) => {
                base.insert((*key).to_owned(), text.clone());
            }
            Some(_) => {
                return Err(format!(
                    "Claude's settings file has a non-string `{key}`, so Orbyn will not edit it."
                ));
            }
        }
    }
    let preserved_fields = object
        .keys()
        .filter(|key| !MANAGED.contains(&key.as_str()))
        .count();
    Ok(Snapshot {
        profile: base.clone(),
        base,
        preserved_fields,
    })
}

pub(crate) fn check_edit(key: &str, value: Option<&str>) -> Result<(), String> {
    if !MANAGED.contains(&key) {
        return Err(format!("Orbyn does not edit `{key}` in Claude's settings."));
    }
    let Some(value) = value else {
        return Ok(());
    };
    if value.is_empty() || value.len() > MAX_VALUE || value.chars().any(char::is_control) {
        return Err(format!(
            "The value for `{key}` is empty, too long, or contains a control character."
        ));
    }
    Ok(())
}

/// Applies edits to the user settings, preserving every unknown key. JSON key order may be
/// normalized by the serializer; no comment can exist in this file.
pub(crate) fn apply(
    raw: &[u8],
    edits: &BTreeMap<String, Option<String>>,
) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| "Claude's settings file is not valid UTF-8 text.".to_owned())?;
    let mut value = parse(text)?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "Claude's settings file is not a JSON object.".to_owned())?;
    for (key, new_value) in edits {
        match new_value {
            Some(text) => {
                object.insert(key.clone(), Value::String(text.clone()));
            }
            None => {
                object.remove(key);
            }
        }
    }
    let mut out = serde_json::to_string_pretty(&value)
        .map_err(|_| "Claude's settings could not be written.".to_owned())?;
    out.push('\n');
    Ok(out.into_bytes())
}

/// Parses written bytes to verify a write before it is kept.
pub(crate) fn verify(raw: &[u8]) -> Result<(), String> {
    snapshot(raw).map(|_| ())
}

/// What Claude's managed policy settings lock. A present but unreadable policy makes every
/// lock unknown, so Orbyn refuses edits instead of guessing.
#[derive(Clone, Debug, Default)]
pub(crate) struct ManagedLocks {
    pub values: BTreeMap<String, String>,
    pub unknown: bool,
}

pub(crate) fn read_managed(path: Option<&Path>) -> ManagedLocks {
    let Some(path) = path else {
        return ManagedLocks::default();
    };
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ManagedLocks::default();
        }
        Err(_) => {
            return ManagedLocks {
                values: BTreeMap::new(),
                unknown: true,
            };
        }
    };
    if !metadata.is_file() || metadata.len() > MAX_POLICY_BYTES {
        return ManagedLocks {
            values: BTreeMap::new(),
            unknown: true,
        };
    }
    let Ok(bytes) = std::fs::read(path) else {
        return ManagedLocks {
            values: BTreeMap::new(),
            unknown: true,
        };
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return ManagedLocks {
            values: BTreeMap::new(),
            unknown: true,
        };
    };
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(text) else {
        return ManagedLocks {
            values: BTreeMap::new(),
            unknown: true,
        };
    };
    let mut values = BTreeMap::new();
    let mut unknown = false;
    for key in MANAGED {
        match object.get(*key) {
            None => {}
            Some(Value::String(text)) => {
                values.insert((*key).to_owned(), text.clone());
            }
            // A managed key with an unexpected shape cannot be evaluated: stay cautious.
            Some(_) => unknown = true,
        }
    }
    ManagedLocks { values, unknown }
}
