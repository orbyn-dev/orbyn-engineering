//! Codex admin requirements read for config ownership: local `requirements.toml` and legacy
//! `managed_config.toml`, the two admin layers Orbyn can read as files.
//!
//! Codex documents `models.new_thread.model` / `model_reasoning_effort` as managed **defaults**
//! that explicit profile values override, so they are notes, not locks. A requirement that
//! directly sets a managed key (`model`, `model_reasoning_effort`) is treated conservatively as
//! a lock: Orbyn refuses that key rather than overriding an admin-set value. A file that exists
//! but cannot be read or parsed makes every lock unknown and refuses edits. Cloud-managed Agent
//! Security requirements and macOS MDM (`com.openai.codex`) are not local files and are not read.

use std::collections::BTreeMap;
use std::path::Path;

use toml_edit::{DocumentMut, Item, Table};

use super::paths::CodexAdminPaths;

/// The lock source shown on a managed value and in refusal text.
pub(crate) const LOCK_SOURCE: &str = "Codex admin requirements";
/// Highest accepted local admin file size; larger files are treated as unreadable.
const MAX_ADMIN_FILE_BYTES: u64 = 1024 * 1024;
/// Longest admin-supplied value echoed in a note.
const MAX_NOTE_VALUE: usize = 120;

pub(crate) const UNREADABLE_REASON: &str = "Codex admin requirements exist but could not be read, so Orbyn cannot tell whether they lock these values. Edits are refused until they can be read.";
pub(crate) const SHARED_BASE_WARNING: &str = "This is the shared Codex config used by Codex connections without their own isolated home. Edits here can change those other connections.";
pub(crate) const SHARED_FALLBACK_REASON: &str = "This connection's own Codex home could not be isolated; this is the shared Codex config, so Orbyn will not edit it here to avoid changing other Codex connections.";
pub(crate) const ISOLATED_NOTE: &str = "This connection has its own isolated Codex home; edits here do not change the shared Codex config or other Codex connections.";

/// What the local admin files say about Orbyn's managed keys.
#[derive(Clone, Debug, Default)]
pub(crate) struct AdminRead {
    /// Managed keys a local admin requirement directly sets; these are refused.
    pub locks: BTreeMap<String, String>,
    /// Plain notes for the config view (admin defaults, constraints, unreadable/limits).
    pub notes: Vec<String>,
    /// True when a local admin file exists but cannot be read or parsed; locks are unknown.
    pub unknown: bool,
    /// True when at least one local Codex admin file exists (readable or not).
    pub present: bool,
}

fn load(path: Option<&Path>) -> Result<Option<DocumentMut>, ()> {
    let Some(path) = path else {
        return Ok(None);
    };
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    if !meta.is_file() || meta.len() > MAX_ADMIN_FILE_BYTES {
        return Err(());
    }
    let text = std::fs::read_to_string(path).map_err(|_| ())?;
    text.parse::<DocumentMut>().map(Some).map_err(|_| ())
}

fn short(value: &str) -> String {
    let value = value.trim();
    if value.chars().count() <= MAX_NOTE_VALUE {
        return value.to_owned();
    }
    value.chars().take(MAX_NOTE_VALUE).collect()
}

fn string_at(table: &Table, key: &str) -> Result<Option<String>, ()> {
    match table.get(key) {
        None => Ok(None),
        Some(Item::Value(value)) => value
            .as_str()
            .map(|text| Some(text.trim().to_owned()).filter(|text| !text.is_empty()))
            .ok_or(()),
        Some(_) => Err(()),
    }
}

fn direct_locks(root: &Table, read: &mut AdminRead) {
    for key in ["model", "model_reasoning_effort"] {
        match root.get(key) {
            None => {}
            Some(Item::Value(value)) => match value.as_str().map(str::trim) {
                Some(value) if !value.is_empty() => {
                    read.locks.insert(key.to_owned(), value.to_owned());
                }
                _ => {
                    read.unknown = true;
                    read.notes.push(format!(
                        "Codex admin requirements set `{key}` to a value Orbyn cannot evaluate; edits are refused."
                    ));
                }
            },
            Some(_) => {
                read.unknown = true;
                read.notes.push(format!(
                    "Codex admin requirements set `{key}` to a value Orbyn cannot evaluate; edits are refused."
                ));
            }
        }
    }
}

/// Local admin requirements/managed config own Codex MCP and permission policy: any direct
/// `approval_policy`/`sandbox_mode` value is recorded, and the caller locks both permission keys
/// whenever a readable local admin layer is present. A structured admin value cannot be
/// evaluated, so locks become unknown rather than guessed.
fn policy_locks(root: &Table, read: &mut AdminRead) {
    for key in ["approval_policy", "sandbox_mode"] {
        match root.get(key) {
            None => {}
            Some(Item::Value(value)) => match value.as_str().map(str::trim) {
                Some(value) if !value.is_empty() => {
                    read.locks.insert(key.to_owned(), value.to_owned());
                }
                _ => {
                    read.unknown = true;
                    read.notes.push(format!(
                        "Codex admin policy sets `{key}` to a structured value Orbyn cannot evaluate; edits are refused."
                    ));
                }
            },
            Some(_) => {
                read.unknown = true;
                read.notes.push(format!(
                    "Codex admin policy sets `{key}` to a structured value Orbyn cannot evaluate; edits are refused."
                ));
            }
        }
    }
}

fn new_thread_defaults(root: &Table, read: &mut AdminRead, origin: &str) -> bool {
    let Some(models) = root.get("models") else {
        return false;
    };
    let Some(models) = models.as_table() else {
        read.unknown = true;
        read.notes.push(
            "Codex admin requirements have a `models` table Orbyn cannot evaluate; edits are refused."
                .to_owned(),
        );
        return true;
    };
    let mut defaults: Vec<String> = Vec::new();
    for (name, item) in models.iter() {
        if name != "new_thread" {
            continue;
        }
        let Some(table) = item.as_table() else {
            read.unknown = true;
            read.notes.push(
                "Codex admin requirements have a `models.new_thread` table Orbyn cannot evaluate; edits are refused."
                    .to_owned(),
            );
            return true;
        };
        for (key, label) in [
            ("model", "model"),
            ("model_reasoning_effort", "reasoning effort"),
        ] {
            match string_at(table, key) {
                Ok(Some(value)) => defaults.push(format!("{label} `{}`", short(&value))),
                Ok(None) => {}
                Err(()) => {
                    read.unknown = true;
                    read.notes.push(format!(
                        "Codex admin requirements set `models.new_thread.{key}` to a value Orbyn cannot evaluate; edits are refused."
                    ));
                    return true;
                }
            }
        }
    }
    if !defaults.is_empty() {
        read.notes.push(format!(
            "{origin} set new-thread defaults: {}; explicit profile values override them, so these keys stay editable.",
            defaults.join(", ")
        ));
    }
    false
}

/// Reads both local admin layers. An unreadable/invalid file wins over a readable peer: locks
/// become unknown and edits must be refused rather than guessed.
pub(crate) fn read_admin(paths: &CodexAdminPaths) -> AdminRead {
    let mut read = AdminRead::default();
    let requirements = load(paths.requirements.as_deref());
    let legacy = load(paths.legacy_managed.as_deref());
    let mut present = false;
    match requirements {
        Err(()) => {
            read.unknown = true;
            read.notes.push(UNREADABLE_REASON.to_owned());
            present = true;
        }
        Ok(Some(doc)) => {
            present = true;
            let root = doc.as_table();
            direct_locks(root, &mut read);
            policy_locks(root, &mut read);
            let _ = new_thread_defaults(root, &mut read, "Codex admin requirements");
            let constrained = [
                "model_provider",
                "model_catalog_json",
                "model_providers",
                "allowedModelProviders",
            ]
            .iter()
            .any(|key| root.contains_key(key));
            if constrained {
                read.notes.push(
                    "Codex admin requirements constrain the model provider or catalog; Orbyn does not edit those settings and does not treat them as locks on model or reasoning effort."
                        .to_owned(),
                );
            }
        }
        Ok(None) => {}
    }
    match legacy {
        Err(()) => {
            read.unknown = true;
            read.notes.push(UNREADABLE_REASON.to_owned());
            present = true;
        }
        Ok(Some(doc)) => {
            present = true;
            let root = doc.as_table();
            policy_locks(root, &mut read);
            let _ = new_thread_defaults(root, &mut read, "Legacy Codex managed_config.toml");
            // Legacy managed_config fields are managed defaults (overridable), not locks;
            // direct top-level model/effort values are defaults for the same reason.
            let mut defaults: Vec<String> = Vec::new();
            for (key, label) in [
                ("model", "model"),
                ("model_reasoning_effort", "reasoning effort"),
            ] {
                match string_at(root, key) {
                    Ok(Some(value)) => defaults.push(format!("{label} `{}`", short(&value))),
                    Ok(None) => {}
                    Err(()) => {
                        read.unknown = true;
                        read.notes.push(format!(
                            "Legacy Codex managed_config.toml sets `{key}` to a value Orbyn cannot evaluate; edits are refused."
                        ));
                    }
                }
            }
            if !defaults.is_empty() {
                read.notes.push(format!(
                    "Legacy Codex managed_config.toml sets managed defaults: {}; explicit profile values override them, so these keys stay editable.",
                    defaults.join(", ")
                ));
            }
        }
        Ok(None) => {}
    }
    if read.unknown {
        read.locks.clear();
    }
    if present && !read.unknown {
        // Admins own MCP/permission policy once a local admin layer exists: both permission
        // keys stay read-only here even when the file sets no explicit value for them.
        for key in ["approval_policy", "sandbox_mode"] {
            read.locks
                .entry(key.to_owned())
                .or_insert_with(|| "Managed by admin policy".to_owned());
        }
        read.notes.push(
            "Codex admin policy owns MCP and permission policy; approval_policy and sandbox_mode stay read-only here."
                .to_owned(),
        );
    }
    read.present = present;
    if present {
        read.notes.push(
            "Cloud-managed or macOS MDM requirements are not read by this service.".to_owned(),
        );
    } else {
        read.notes.push(
            "No local Codex admin requirements lock these values. Cloud-managed or macOS MDM requirements are not read by this service."
                .to_owned(),
        );
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::providers::config_ownership::paths::ConfigPaths;
    use crate::testing::TempDir;

    fn paths(dir: &TempDir) -> CodexAdminPaths {
        ConfigPaths {
            provider_home: Some(dir.path().to_owned()),
        }
        .codex_admin_paths()
    }

    #[test]
    fn documented_new_thread_defaults_and_provider_constraints_are_notes_not_locks() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join("codex-requirements.toml"),
            "allowed_approval_policies = [\"never\"]\nmodel_provider = \"managed\"\n[models.new_thread]\nmodel = \"gpt-6.2-sol\"\nmodel_reasoning_effort = \"high\"\n",
        )
        .unwrap();
        let read = read_admin(&paths(&dir));
        assert!(!read.unknown);
        // New-thread defaults do not lock model/effort, but a local admin file still owns MCP
        // and permission policy, so the two permission keys stay locked.
        assert!(!read.locks.contains_key("model"));
        assert!(!read.locks.contains_key("model_reasoning_effort"));
        assert_eq!(
            read.locks.get("approval_policy").map(String::as_str),
            Some("Managed by admin policy")
        );
        assert_eq!(
            read.locks.get("sandbox_mode").map(String::as_str),
            Some("Managed by admin policy")
        );
        assert!(read.notes.iter().any(|note| note.contains("gpt-6.2-sol")
            && note.contains("high")
            && note.contains("stay editable")));
        assert!(
            read.notes
                .iter()
                .any(|note| note.contains("model provider or catalog"))
        );
    }

    #[test]
    fn a_direct_admin_managed_key_is_a_lock() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join("codex-requirements.toml"),
            "model = \"gpt-6.2-sol\"\nmodel_reasoning_effort = \"high\"\n",
        )
        .unwrap();
        let read = read_admin(&paths(&dir));
        assert!(!read.unknown);
        assert_eq!(
            read.locks.get("model").map(String::as_str),
            Some("gpt-6.2-sol")
        );
        assert_eq!(
            read.locks.get("model_reasoning_effort").map(String::as_str),
            Some("high")
        );
    }

    #[test]
    fn an_unreadable_or_invalid_admin_file_makes_locks_unknown() {
        let dir = TempDir::new();
        std::fs::write(dir.path().join("codex-requirements.toml"), "[not toml").unwrap();
        let read = read_admin(&paths(&dir));
        assert!(read.unknown);
        assert!(read.locks.is_empty());
        assert!(
            read.notes
                .iter()
                .any(|note| note.contains("could not be read"))
        );

        let dir = TempDir::new();
        std::fs::create_dir(dir.path().join("codex-requirements.toml")).unwrap();
        assert!(
            read_admin(&paths(&dir)).unknown,
            "a directory at the admin path is unreadable"
        );
    }

    #[test]
    fn legacy_managed_config_values_are_defaults_and_missing_files_are_honest() {
        let dir = TempDir::new();
        std::fs::write(
            dir.path().join("codex-managed-config.toml"),
            "model = \"legacy-model\"\nmodel_reasoning_effort = \"low\"\n",
        )
        .unwrap();
        let read = read_admin(&paths(&dir));
        assert!(!read.unknown);
        // Legacy model/effort values are managed defaults, not locks; the legacy admin layer
        // still owns MCP and permission policy, so the two permission keys are locked.
        assert!(!read.locks.contains_key("model"));
        assert!(!read.locks.contains_key("model_reasoning_effort"));
        assert_eq!(
            read.locks.get("approval_policy").map(String::as_str),
            Some("Managed by admin policy")
        );
        assert_eq!(
            read.locks.get("sandbox_mode").map(String::as_str),
            Some("Managed by admin policy")
        );
        assert!(
            read.notes
                .iter()
                .any(|note| note.contains("legacy-model") && note.contains("stay editable"))
        );

        let empty = TempDir::new();
        let read = read_admin(&paths(&empty));
        assert!(!read.unknown);
        assert!(read.locks.is_empty());
        assert!(
            read.notes
                .iter()
                .any(|note| note.contains("No local Codex admin requirements"))
        );
    }
}
