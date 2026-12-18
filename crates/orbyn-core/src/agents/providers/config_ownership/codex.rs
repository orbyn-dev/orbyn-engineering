//! Codex's own profile: `$CODEX_HOME/config.toml` (or `~/.codex/config.toml`), edited with
//! `toml_edit` so comments, tables and unknown keys survive a write. An active
//! `profile = "name"` overrides base values from `[profiles.<name>]`; an edit goes to the
//! layer that currently takes effect, and a removal clears both the base and that profile.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use toml_edit::{DocumentMut, Item, Table, Value};

use super::ConfigManagedKey;
use super::mcp;

/// Keys Orbyn edits in the Codex profile. Every other key and table is preserved.
pub(crate) const MANAGED: &[&str] = &[
    "model",
    "model_reasoning_effort",
    "approval_policy",
    "sandbox_mode",
];
/// Closed Codex values for the two structured permission keys.
const APPROVAL_POLICIES: &[&str] = &["untrusted", "on-request", "never"];
const SANDBOX_MODES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];

fn is_policy_key(key: &str) -> bool {
    matches!(key, "approval_policy" | "sandbox_mode")
}
/// Longest managed value Orbyn accepts.
const MAX_VALUE: usize = 256;

pub(crate) fn managed_keys() -> Vec<ConfigManagedKey> {
    vec![
        ConfigManagedKey {
            key: "model".to_owned(),
            label: "Model".to_owned(),
            allowed: Vec::new(),
            editable: true,
        },
        ConfigManagedKey {
            key: "model_reasoning_effort".to_owned(),
            label: "Reasoning effort".to_owned(),
            allowed: Vec::new(),
            editable: true,
        },
        ConfigManagedKey {
            key: "approval_policy".to_owned(),
            label: "Approval policy".to_owned(),
            allowed: APPROVAL_POLICIES
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            editable: true,
        },
        ConfigManagedKey {
            key: "sandbox_mode".to_owned(),
            label: "Sandbox mode".to_owned(),
            allowed: SANDBOX_MODES
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            editable: true,
        },
    ]
}

/// What a read found in the file: base and active-profile values and how many other
/// top-level fields the file keeps.
#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub active_profile: Option<String>,
    pub base: BTreeMap<String, String>,
    /// Base values after the active named profile is applied.
    pub profile: BTreeMap<String, String>,
    /// Keys the active named profile sets, so an edit writes to that layer.
    pub profile_overrides: BTreeSet<String>,
    pub preserved_fields: usize,
    /// Permission keys that carry a non-string (for example granular) Codex value. They are
    /// preserved untouched and never edited; an edit to one is refused with its own reason.
    pub structured: BTreeMap<String, String>,
    /// Current `mcp_servers` names/transports (never values) and whether its shape is editable.
    pub mcp: mcp::McpState,
}

/// Decodes the file bytes as UTF-8. Invalid bytes are reported without echoing their text.
pub(crate) fn decode(raw: &[u8]) -> Result<String, String> {
    std::str::from_utf8(raw)
        .map(str::to_owned)
        .map_err(|_| "The profile is not valid UTF-8 text.".to_owned())
}

/// Parses the document. The provider's error text can quote the file, so only a plain
/// message leaves this function.
fn parse(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|_| {
        "The Codex profile is not valid TOML. Fix it in the provider's own configuration, then recheck."
            .to_owned()
    })
}

fn string_at(table: &Table, key: &str) -> Result<Option<String>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(item) => item
            .as_str()
            .map(|value| Some(value.to_owned()))
            .ok_or_else(|| {
                format!("The Codex profile has a non-string `{key}`, so Orbyn will not edit it.")
            }),
    }
}

/// Reads one layer's managed string values and records any structured permission values.
fn read_layer(
    table: &Table,
    structured: &mut BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut values = BTreeMap::new();
    for key in MANAGED {
        match table.get(key) {
            None => {}
            Some(item) => match item.as_str() {
                Some(value) => {
                    values.insert((*key).to_owned(), value.to_owned());
                }
                // A granular/structured permission value is Codex's own shape; Orbyn preserves
                // it untouched instead of guessing or failing the whole profile read.
                None if is_policy_key(key) => {
                    structured.insert((*key).to_owned(), "Structured value".to_owned());
                }
                None => {
                    return Err(format!(
                        "The Codex profile has a non-string `{key}`, so Orbyn will not edit it."
                    ));
                }
            },
        }
    }
    Ok(values)
}

/// Reads the managed values from the current bytes.
pub(crate) fn snapshot(raw: &[u8]) -> Result<Snapshot, String> {
    let text = decode(raw)?;
    let doc = parse(&text)?;
    let root = doc.as_table();
    let active_profile = string_at(root, "profile")?;
    let mut base_structured = BTreeMap::new();
    let base = read_layer(root, &mut base_structured)?;
    let mut profile = base.clone();
    let mut profile_overrides = BTreeSet::new();
    let mut structured = base_structured;
    if let Some(name) = &active_profile
        && let Some(profiles) = root.get("profiles")
    {
        let profiles = profiles.as_table().ok_or_else(|| {
            "The Codex profile's `profiles` is not a table, so Orbyn will not edit it.".to_owned()
        })?;
        if let Some(entry) = profiles.get(name) {
            let entry = entry.as_table().ok_or_else(|| {
                format!("The Codex profile's `profiles.{name}` is not a table, so Orbyn will not edit it.")
            })?;
            let mut layer_structured = BTreeMap::new();
            let layer = read_layer(entry, &mut layer_structured)?;
            for (key, value) in layer {
                structured.remove(&key);
                profile_overrides.insert(key.clone());
                profile.insert(key, value);
            }
            for key in layer_structured.keys() {
                // A structured profile value overrides any base string for that key.
                profile.remove(key);
                profile_overrides.remove(key);
            }
            structured.extend(layer_structured);
        }
    }
    let preserved_fields = root
        .iter()
        .filter(|(key, _)| {
            (!MANAGED.contains(key) || structured.contains_key(*key)) && *key != "profile"
        })
        .count();
    Ok(Snapshot {
        active_profile,
        base,
        profile,
        profile_overrides,
        preserved_fields,
        structured,
        mcp: mcp::state(root),
    })
}

/// Refuses a key Orbyn does not manage and a value Codex could not read. Exact effort levels
/// are Codex's own to validate at launch, so this checks the shape only.
pub(crate) fn check_edit(key: &str, value: Option<&str>) -> Result<(), String> {
    if !MANAGED.contains(&key) {
        return Err(format!("Orbyn does not edit `{key}` in the Codex profile."));
    }
    let Some(value) = value else {
        return Ok(());
    };
    if value.is_empty() || value.len() > MAX_VALUE || value.chars().any(char::is_control) {
        return Err(format!(
            "The value for `{key}` is empty, too long, or contains a control character."
        ));
    }
    if key == "model_reasoning_effort"
        && !value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        return Err(
            "Codex's `model_reasoning_effort` is a lowercase level such as low, medium or high."
                .to_owned(),
        );
    }
    if key == "approval_policy" && !APPROVAL_POLICIES.contains(&value) {
        return Err(format!(
            "Codex approval_policy must be one of: {}.",
            APPROVAL_POLICIES.join(", ")
        ));
    }
    if key == "sandbox_mode" && !SANDBOX_MODES.contains(&value) {
        return Err(format!(
            "Codex sandbox_mode must be one of: {}.",
            SANDBOX_MODES.join(", ")
        ));
    }
    Ok(())
}

/// Applies edits to the current bytes, keeping comments and unknown fields. A value is written
/// to the active profile when that profile sets the key, else to the base. A removal clears
/// both the base and the active profile's value.
pub(crate) fn apply(
    raw: &[u8],
    active_profile: Option<&str>,
    edits: &BTreeMap<String, Option<String>>,
    mcp_ops: &[mcp::McpOp],
) -> Result<Vec<u8>, String> {
    let text = decode(raw)?;
    let mut doc = if text.trim().is_empty() {
        DocumentMut::new()
    } else {
        parse(&text)?
    };
    for (key, value) in edits {
        match value {
            Some(value) => {
                let in_profile = active_profile.is_some_and(|name| {
                    profile_table(&doc, name).is_some_and(|table| table.get(key).is_some())
                });
                match (active_profile, in_profile) {
                    (Some(name), true) => {
                        let profiles = ensure_table(doc.as_table_mut(), "profiles")?;
                        let profile = ensure_table(profiles, name)?;
                        set_value(profile, key, value);
                    }
                    _ => set_value(doc.as_table_mut(), key, value),
                }
            }
            None => {
                if let Some(leftover) = remove_keeping_comments(doc.as_table_mut(), key) {
                    append_trailing(&mut doc, &leftover);
                }
                if let Some(name) = active_profile
                    && let Some(profiles) = doc
                        .as_table_mut()
                        .get_mut("profiles")
                        .and_then(Item::as_table_mut)
                    && let Some(profile) = profiles.get_mut(name).and_then(Item::as_table_mut)
                    && let Some(leftover) = remove_keeping_comments(profile, key)
                {
                    let existing = profile
                        .decor()
                        .prefix()
                        .and_then(|prefix| prefix.as_str())
                        .unwrap_or("")
                        .to_owned();
                    profile
                        .decor_mut()
                        .set_prefix(format!("{leftover}{existing}"));
                }
            }
        }
    }
    mcp::apply(&mut doc, mcp_ops)?;
    Ok(doc.to_string().into_bytes())
}

/// Removes a key while keeping the comments and blank lines that sat before it (and any
/// inline comment on its value). The kept text moves to the next key in the same table, or
/// is returned when there is none so the caller can keep it at the table's end.
fn remove_keeping_comments(table: &mut Table, key: &str) -> Option<String> {
    let names: Vec<String> = table.iter().map(|(name, _)| name.to_owned()).collect();
    let index = names.iter().position(|name| name == key)?;
    let next = names.get(index + 1).cloned();
    let (removed_key, removed_item) = table.remove_entry(key)?;
    let mut carried = removed_key
        .leaf_decor()
        .prefix()
        .and_then(|prefix| prefix.as_str())
        .unwrap_or("")
        .to_owned();
    let inline = removed_item
        .as_value()
        .and_then(|value| value.decor().suffix())
        .and_then(|suffix| suffix.as_str())
        .unwrap_or("");
    if inline.contains('#') {
        if !carried.is_empty() && !carried.ends_with('\n') {
            carried.push('\n');
        }
        carried.push_str(inline.trim());
        carried.push('\n');
    }
    if let Some(next) = next
        && let Some((mut next_key, _)) = table.get_key_value_mut(&next)
    {
        let existing = next_key
            .leaf_decor()
            .prefix()
            .and_then(|prefix| prefix.as_str())
            .unwrap_or("")
            .to_owned();
        next_key
            .leaf_decor_mut()
            .set_prefix(format!("{carried}{existing}"));
        return None;
    }
    (!carried.is_empty()).then_some(carried)
}

/// Keeps carried comments at the end of the document when no following key exists.
fn append_trailing(doc: &mut DocumentMut, carried: &str) {
    let existing = doc.trailing().as_str().unwrap_or("").to_owned();
    let mut combined = existing;
    if !combined.is_empty() && !combined.ends_with('\n') {
        combined.push('\n');
    }
    combined.push_str(carried);
    doc.set_trailing(combined);
}

fn profile_table<'a>(doc: &'a DocumentMut, name: &str) -> Option<&'a Table> {
    doc.as_table()
        .get("profiles")?
        .as_table()?
        .get(name)?
        .as_table()
}

fn ensure_table<'a>(table: &'a mut Table, key: &str) -> Result<&'a mut Table, String> {
    let item = table.entry(key).or_insert_with(toml_edit::table);
    item.as_table_mut()
        .ok_or_else(|| format!("`{key}` is not a table in the Codex profile."))
}

/// Sets a string value while keeping the old value's decor, so an inline comment survives.
fn set_value(table: &mut Table, key: &str, text: &str) {
    if let Some(item) = table.get_mut(key) {
        let decor = item.as_value().map(|old| old.decor().clone());
        let mut value = Value::from(text);
        if let Some(decor) = decor {
            *value.decor_mut() = decor;
        }
        *item = Item::Value(value);
    } else {
        table.insert(key, toml_edit::value(text));
    }
}

/// Parses written bytes to verify a write before it is kept.
pub(crate) fn verify(raw: &[u8]) -> Result<(), String> {
    let text = decode(raw)?;
    if text.trim().is_empty() {
        return Ok(());
    }
    parse(&text).map(|_| ())
}
