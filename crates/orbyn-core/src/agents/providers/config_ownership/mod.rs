//! Config ownership for supported harness profiles. Orbyn reads the effective source and
//! overrides (managed policy, Orbyn-only defaults, the provider's own profile, and a named
//! profile's override), previews an edit, writes it atomically with conflict detection and
//! rollback, and resets the managed keys. Every other key, table and comment is preserved.
//! Unsupported providers report reopening their native configuration instead of editing it.

mod atomic;
mod claude;
mod codex;
mod codex_admin;
mod locks;
mod native_policy;
mod paths;
mod service;
mod snapshot;

pub(crate) use paths::{CodexAdminPaths, ConfigPaths};

use std::collections::BTreeMap;
use std::path::Path;

use orbyn_contracts::{
    AppliesTiming, ConfigChange, ConfigEdit, ConfigManagedKey, ConfigShadow, ConfigUnsupported,
    ConfigValue, ConfigValueSource, ProviderConfigApplyResult, ProviderConfigPreview,
    ProviderConfigPreviewRequest, ProviderConfigView,
};
use serde_json::Value;

use crate::error::{CoreError, Result};

use atomic::RawProfile;
use service::layer_of;

/// The profile format Orbyn can safely read and edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdapterKind {
    /// Codex `config.toml`, edited with `toml_edit`: comments survive.
    CodexToml,
    /// Claude `settings.json`, strict JSON: no comments exist; unknown keys survive.
    ClaudeJson,
}

impl AdapterKind {
    fn format(self) -> &'static str {
        match self {
            Self::CodexToml => "toml",
            Self::ClaudeJson => "json",
        }
    }

    fn managed_keys(self) -> Vec<ConfigManagedKey> {
        match self {
            Self::CodexToml => codex::managed_keys(),
            Self::ClaudeJson => claude::managed_keys(),
        }
    }

    fn check_edit(self, key: &str, value: Option<&str>) -> std::result::Result<(), String> {
        match self {
            Self::CodexToml => codex::check_edit(key, value),
            Self::ClaudeJson => claude::check_edit(key, value),
        }
    }

    fn verify(self, raw: &[u8]) -> std::result::Result<(), String> {
        match self {
            Self::CodexToml => codex::verify(raw),
            Self::ClaudeJson => claude::verify(raw),
        }
    }
}

/// A supported profile and everything a read or edit needs to know about it.
#[derive(Clone, Debug)]
pub(crate) struct ProfilePlan {
    pub engine: String,
    pub connection: Option<String>,
    pub kind: AdapterKind,
    pub path: std::path::PathBuf,
    /// Orbyn-only defaults for this connection, keyed by profile key. Never in the file.
    pub orbyn_defaults: BTreeMap<String, String>,
    /// Claude's managed policy settings file, when one can exist on this platform.
    pub managed_policy: Option<std::path::PathBuf>,
    /// Local Codex admin requirement files to read (Codex only).
    pub admin: Option<CodexAdminPaths>,
    /// True when this profile is the shared Codex config (base engine or a fallback).
    pub shared: bool,
    /// Shared-config warning shown on the view, when one applies.
    pub shared_warning: Option<String>,
    /// Whole-file read-only reason not caused by admin locks (for example shared fallback).
    pub forced_read_only: Option<String>,
    /// Plain note about the profile scope (for example an isolated instance home).
    pub scope_note: Option<String>,
    /// Orbyn's private data folder; prior-version snapshots live under it.
    pub data_dir: std::path::PathBuf,
}

/// One read of a profile with every layer resolved.
#[derive(Clone, Debug)]
struct Snapshot {
    active_profile: Option<String>,
    base: BTreeMap<String, String>,
    profile: BTreeMap<String, String>,
    profile_overrides: std::collections::BTreeSet<String>,
    preserved_fields: usize,
    locks: BTreeMap<String, String>,
    locks_unknown: bool,
    lock_source: Option<String>,
    read_only_reason: Option<String>,
    notes: Vec<String>,
    /// Managed keys carrying a structured Codex value Orbyn preserves but never edits.
    structured: BTreeMap<String, String>,
}

enum Resolution {
    Supported(Box<ProfilePlan>),
    Unsupported(Box<ProviderConfigView>),
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn unsupported_view(
    engine: &str,
    connection: Option<&str>,
    unsupported: ConfigUnsupported,
    format: Option<&str>,
    path: Option<&Path>,
    exists: bool,
    notes: Vec<String>,
) -> ProviderConfigView {
    ProviderConfigView {
        engine: engine.to_owned(),
        connection: connection.map(str::to_owned),
        supported: false,
        format: format.map(str::to_owned),
        path: path.map(path_text),
        exists,
        generation: None,
        active_profile: None,
        managed_keys: Vec::new(),
        values: Vec::new(),
        preserved_fields: 0,
        unsupported: Some(unsupported),
        locks_unknown: false,
        shared: false,
        shared_warning: None,
        read_only: false,
        read_only_reason: None,
        applies: AppliesTiming::Restart,
        notes,
        previous: None,
    }
}

fn read_snapshot(plan: &ProfilePlan, raw: &RawProfile) -> std::result::Result<Snapshot, String> {
    match plan.kind {
        AdapterKind::CodexToml => {
            let codex = codex::snapshot(&raw.bytes)?;
            let admin = plan
                .admin
                .as_ref()
                .map(codex_admin::read_admin)
                .unwrap_or_default();
            let mut notes = Vec::new();
            if let Some(name) = &codex.active_profile {
                notes.push(format!(
                    "The active profile `{name}` overrides base values; an edit goes to whichever sets the key."
                ));
            }
            if !raw.exists {
                notes.push("The profile does not exist yet; saving a value creates it.".to_owned());
            }
            notes.push(
                "Comments and unknown fields are preserved. Other Codex configuration, including environment variables, is not shown."
                    .to_owned(),
            );
            notes.extend(admin.notes);
            if let Some(note) = &plan.scope_note {
                notes.push(note.clone());
            }
            let read_only_reason = if admin.unknown {
                Some(codex_admin::UNREADABLE_REASON.to_owned())
            } else {
                plan.forced_read_only.clone()
            };
            Ok(Snapshot {
                active_profile: codex.active_profile,
                base: codex.base,
                profile: codex.profile,
                profile_overrides: codex.profile_overrides,
                preserved_fields: codex.preserved_fields,
                locks: admin.locks,
                locks_unknown: admin.unknown,
                lock_source: Some(codex_admin::LOCK_SOURCE.to_owned()),
                read_only_reason,
                notes,
                structured: codex.structured,
            })
        }
        AdapterKind::ClaudeJson => {
            let settings = claude::snapshot(&raw.bytes)?;
            let managed = claude::read_managed(plan.managed_policy.as_deref());
            let mut notes = Vec::new();
            if !raw.exists {
                notes.push(
                    "The settings file does not exist yet; saving a value creates it.".to_owned(),
                );
            }
            notes.push(
                "This file is JSON: it has no comments, and keys Orbyn does not manage are preserved. Claude environment variables and project settings are not shown."
                    .to_owned(),
            );
            if managed.unknown {
                notes.push(
                    "Claude managed policy settings exist but could not be read; edits are refused until they can be read."
                        .to_owned(),
                );
            } else if managed.values.is_empty() {
                notes.push("No Claude managed policy settings lock these values.".to_owned());
            } else {
                notes.push("Claude managed policy settings lock the values they set.".to_owned());
            }
            Ok(Snapshot {
                active_profile: None,
                base: settings.base,
                profile: settings.profile,
                profile_overrides: Default::default(),
                preserved_fields: settings.preserved_fields,
                locks: managed.values,
                locks_unknown: managed.unknown,
                lock_source: Some("Claude managed policy settings".to_owned()),
                read_only_reason: managed.unknown.then(|| {
                    "Claude managed policy settings exist but could not be read, so Orbyn cannot tell whether they lock these values. Edits are refused until they can be read."
                        .to_owned()
                }),
                notes,
                structured: BTreeMap::new(),
            })
        }
    }
}

fn build_view(plan: &ProfilePlan, raw: &RawProfile, snapshot: &Snapshot) -> ProviderConfigView {
    let managed = plan.kind.managed_keys();
    let locks_unknown = snapshot.locks_unknown;
    let read_only = locks_unknown || snapshot.read_only_reason.is_some();
    let managed_keys: Vec<ConfigManagedKey> = managed
        .iter()
        .cloned()
        .map(|mut key| {
            if read_only
                || snapshot.locks.contains_key(&key.key)
                || snapshot.structured.contains_key(&key.key)
            {
                key.editable = false;
            }
            key
        })
        .collect();
    let values: Vec<ConfigValue> = managed_keys
        .iter()
        .map(|managed| {
            let orbyn_default = plan.orbyn_defaults.get(&managed.key);
            let layers = layer_of(snapshot, &managed.key, orbyn_default);
            let effective = layers.first().map(|(_, _, value)| value.clone());
            let effective_source = layers
                .first()
                .map(|(source, _, _)| *source)
                .unwrap_or(ConfigValueSource::ProviderDefault);
            let overridden = layers
                .iter()
                .skip(1)
                .map(|(source, detail, value)| ConfigShadow {
                    value: value.clone(),
                    source: *source,
                    source_detail: detail.clone(),
                })
                .collect();
            let lock = snapshot.locks.get(&managed.key);
            let structured = snapshot.structured.get(&managed.key);
            ConfigValue {
                key: managed.key.clone(),
                effective,
                effective_source,
                orbyn_default: orbyn_default.cloned(),
                profile: snapshot.profile.get(&managed.key).cloned(),
                profile_base: snapshot.base.get(&managed.key).cloned(),
                locked_value: lock
                    .cloned()
                    .or_else(|| structured.map(|value| value.clone())),
                locked_by: lock
                    .map(|_| {
                        snapshot
                            .lock_source
                            .clone()
                            .unwrap_or_else(|| "Managed policy".to_owned())
                    })
                    .or_else(|| structured.map(|_| "Codex config.toml".to_owned())),
                overridden,
            }
        })
        .collect();
    ProviderConfigView {
        engine: plan.engine.clone(),
        connection: plan.connection.clone(),
        supported: true,
        format: Some(plan.kind.format().to_owned()),
        path: Some(path_text(&plan.path)),
        exists: raw.exists,
        generation: Some(raw.generation.clone()),
        active_profile: snapshot.active_profile.clone(),
        managed_keys,
        values,
        preserved_fields: snapshot.preserved_fields,
        unsupported: None,
        locks_unknown,
        shared: plan.shared,
        shared_warning: plan.shared_warning.clone(),
        read_only,
        read_only_reason: snapshot.read_only_reason.clone(),
        applies: AppliesTiming::Restart,
        notes: snapshot.notes.clone(),
        previous: snapshot::previous_metadata(plan, &raw.generation),
    }
}

fn effective_value(
    snapshot: &Snapshot,
    key: &str,
    orbyn: &BTreeMap<String, String>,
) -> Option<String> {
    snapshot
        .locks
        .get(key)
        .cloned()
        .or_else(|| orbyn.get(key).cloned())
        .or_else(|| snapshot.profile.get(key).cloned())
}

fn invalid(reason: String) -> CoreError {
    CoreError::Invalid(reason)
}

fn refused(status: u16, code: &'static str, message: String, detail: Value) -> CoreError {
    CoreError::Refused {
        status,
        code,
        message,
        detail,
    }
}

fn conflict(current: &str, expected: &str) -> CoreError {
    refused(
        409,
        "config_conflict",
        "The profile file changed since it was read. Nothing was written; re-read it and try again."
            .to_owned(),
        serde_json::json!({
            "current_generation": current,
            "expected_generation": expected,
        }),
    )
}

fn unreadable_edit(reason: String) -> CoreError {
    CoreError::Unsupported(reason)
}

fn normalize_edits(
    kind: AdapterKind,
    edits: &[ConfigEdit],
    reset: bool,
) -> Result<BTreeMap<String, Option<String>>> {
    if reset && !edits.is_empty() {
        return Err(invalid("Send either edits or reset, not both.".to_owned()));
    }
    if reset {
        return Ok(kind
            .managed_keys()
            .into_iter()
            .map(|key| (key.key, None))
            .collect());
    }
    let mut out = BTreeMap::new();
    for edit in edits {
        if out.contains_key(&edit.key) {
            return Err(invalid(format!("`{}` is listed twice.", edit.key)));
        }
        let value = edit.value.as_deref().map(str::trim);
        if value == Some("") {
            return Err(invalid(format!(
                "The value for `{}` is empty. Clear the key instead.",
                edit.key
            )));
        }
        kind.check_edit(&edit.key, value).map_err(invalid)?;
        out.insert(edit.key.clone(), value.map(str::to_owned));
    }
    Ok(out)
}

fn changes_for(
    plan: &ProfilePlan,
    snapshot: &Snapshot,
    edits: &BTreeMap<String, Option<String>>,
) -> Vec<ConfigChange> {
    let mut after_base = snapshot.base.clone();
    let mut after_profile = snapshot.profile.clone();
    let mut after_overrides = snapshot.profile_overrides.clone();
    for (key, value) in edits {
        match value {
            Some(value) => {
                if after_overrides.contains(key) {
                    after_profile.insert(key.clone(), value.clone());
                } else {
                    after_base.insert(key.clone(), value.clone());
                    after_profile.insert(key.clone(), value.clone());
                }
            }
            None => {
                after_base.remove(key);
                after_profile.remove(key);
                after_overrides.remove(key);
            }
        }
    }
    let mut changes = Vec::new();
    for managed in plan.kind.managed_keys() {
        let key = managed.key;
        let Some(after) = edits.get(&key) else {
            continue;
        };
        let before = snapshot.profile.get(&key).cloned();
        if before == *after {
            continue;
        }
        let effective_before = effective_value(snapshot, &key, &plan.orbyn_defaults);
        let effective_after = snapshot
            .locks
            .get(&key)
            .cloned()
            .or_else(|| plan.orbyn_defaults.get(&key).cloned())
            .or_else(|| after_profile.get(&key).cloned());
        changes.push(ConfigChange {
            key,
            before,
            after: after.clone(),
            effective_before,
            effective_after,
        });
    }
    changes
}

impl ProfilePlan {
    fn state(&self) -> Result<(RawProfile, Snapshot)> {
        let raw = atomic::read_profile(&self.path).map_err(unreadable_edit)?;
        let snapshot = read_snapshot(self, &raw).map_err(unreadable_edit)?;
        Ok((raw, snapshot))
    }

    pub(crate) fn preview(
        &self,
        request: &ProviderConfigPreviewRequest,
    ) -> Result<ProviderConfigPreview> {
        let _guard = atomic::lock_writes();
        let (raw, snapshot) = self.state()?;
        let edits = normalize_edits(self.kind, &request.edits, request.reset)?;
        let edits = if request.reset {
            // Reset clears only editable managed keys; a structured permission value is
            // preserved untouched because Orbyn cannot represent or rewrite it safely.
            edits
                .into_iter()
                .filter(|(key, _)| !snapshot.structured.contains_key(key))
                .collect()
        } else {
            locks::check_structured(&snapshot, &edits)?;
            edits
        };
        locks::check_locks(&snapshot, &edits)?;
        let changes = changes_for(self, &snapshot, &edits);
        Ok(ProviderConfigPreview {
            config: build_view(self, &raw, &snapshot),
            unchanged: changes.is_empty(),
            changes,
            preserves_comments: self.kind == AdapterKind::CodexToml,
            preserves_unknown_fields: true,
        })
    }

    pub(crate) fn write(
        &self,
        edits: &[ConfigEdit],
        reset: bool,
        expected_generation: &str,
    ) -> Result<ProviderConfigApplyResult> {
        let _guard = atomic::lock_writes();
        let raw = atomic::read_profile(&self.path).map_err(unreadable_edit)?;
        let snapshot = read_snapshot(self, &raw).map_err(unreadable_edit)?;
        if raw.generation != expected_generation {
            return Err(conflict(&raw.generation, expected_generation));
        }
        let edits = normalize_edits(self.kind, edits, reset)?;
        let edits = if reset {
            edits
                .into_iter()
                .filter(|(key, _)| !snapshot.structured.contains_key(key))
                .collect()
        } else {
            locks::check_structured(&snapshot, &edits)?;
            edits
        };
        locks::check_locks(&snapshot, &edits)?;
        let changes = changes_for(self, &snapshot, &edits);
        if changes.is_empty() {
            return Ok(ProviderConfigApplyResult {
                config: build_view(self, &raw, &snapshot),
                changes,
                unchanged: true,
                prior_generation: None,
            });
        }
        let new_bytes = match self.kind {
            AdapterKind::CodexToml => {
                codex::apply(&raw.bytes, snapshot.active_profile.as_deref(), &edits)
            }
            AdapterKind::ClaudeJson => claude::apply(&raw.bytes, &edits),
        }
        .map_err(|message| refused(500, "config_write_failed", message, Value::Null))?;
        let prior = raw.exists.then_some(raw.bytes.as_slice());
        let kind = self.kind;
        atomic::write_atomic(&self.path, &new_bytes, prior, |written| {
            kind.verify(written)
        })
        .map_err(|message| refused(500, "config_write_failed", message, Value::Null))?;
        let raw_after = atomic::read_profile(&self.path).map_err(|reason| {
            CoreError::Internal(format!(
                "The written profile could not be read back: {reason}"
            ))
        })?;
        let snapshot_after = read_snapshot(self, &raw_after).map_err(|reason| {
            CoreError::Internal(format!(
                "The written profile could not be read back: {reason}"
            ))
        })?;
        // Keep the version this write replaced (only when a file existed before it).
        snapshot::remember(self, &raw, &raw_after);
        Ok(ProviderConfigApplyResult {
            config: build_view(self, &raw_after, &snapshot_after),
            changes,
            unchanged: false,
            prior_generation: Some(raw.generation),
        })
    }

    pub(crate) fn reset(&self, expected_generation: &str) -> Result<ProviderConfigApplyResult> {
        self.write(&[], true, expected_generation)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "admin_tests.rs"]
mod admin_tests;

#[cfg(test)]
#[path = "native_policy_tests.rs"]
mod native_policy_tests;

#[cfg(test)]
mod policy_tests;

#[cfg(test)]
#[path = "restore_tests.rs"]
mod restore_tests;
