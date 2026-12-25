//! Bounded prior-version snapshots for supported provider profiles. One snapshot per profile
//! path, kept in Orbyn's private data folder (0700 folder, 0600 file), captured only after a
//! successful verified write or reset, and dropped when it expires (7 days), when the file
//! changes outside Orbyn, or after a successful restore. Reads return metadata only; the
//! prior bytes never leave this module except to be written back to the profile itself.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use orbyn_contracts::{ConfigChange, ConfigPreviousVersion, ProviderConfigApplyResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::atomic::{MAX_PROFILE_BYTES, RawProfile};
use super::*;

const VERSION: u32 = 1;
/// How long a replaced version stays restorable.
pub(crate) const RETENTION_DAYS: i64 = 7;
/// Largest snapshot store file Orbyn reads: the prior profile plus its JSON envelope.
const MAX_PREVIOUS_FILE_BYTES: u64 = MAX_PROFILE_BYTES + 64 * 1024;
const DIRECTORY: &str = "provider-profiles";
const FILE: &str = "previous.json";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct PreviousFile {
    version: u32,
    profile_path: String,
    written_at: String,
    generation_before: String,
    generation_after: String,
    bytes: String,
    sha256: String,
}

enum Loaded {
    /// No snapshot, or one that expired or belongs to another file state.
    Absent,
    /// Present but unreadable, tampered with, or for another path.
    Malformed,
    Valid(PreviousFile),
}

fn safe_engine(engine: &str) -> String {
    let mut out: String = engine
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .take(48)
        .collect();
    if out.is_empty() {
        out.push_str("engine");
    }
    out
}

/// `<data_dir>/provider-profiles/<engine>-<sha256(profile path)[..16]>/previous.json`.
fn snapshot_dir(plan: &ProfilePlan) -> PathBuf {
    let path = plan.path.to_string_lossy();
    let hash = crate::util::sha256_hex(path.as_bytes());
    plan.data_dir
        .join(DIRECTORY)
        .join(format!("{}-{}", safe_engine(&plan.engine), &hash[..16]))
}

fn prune(dir: &Path) {
    let _ = fs::remove_file(dir.join(FILE));
    let _ = fs::remove_dir(dir);
}

fn expired(written_at: &str) -> bool {
    let Ok(at) =
        time::OffsetDateTime::parse(written_at, &time::format_description::well_known::Rfc3339)
    else {
        return true;
    };
    time::OffsetDateTime::now_utc() - at > time::Duration::days(RETENTION_DAYS)
}

/// Loads the stored snapshot for `plan`, pruning one that is expired, for another file
/// generation or unreadable. `Absent` includes an expired or outdated snapshot.
fn load(plan: &ProfilePlan, current_generation: &str) -> Loaded {
    let dir = snapshot_dir(plan);
    let file = dir.join(FILE);
    let metadata = match fs::symlink_metadata(&file) {
        Ok(metadata) => metadata,
        Err(_) => return Loaded::Absent,
    };
    if metadata.file_type().is_symlink()
        || !metadata.is_file()
        || metadata.len() > MAX_PREVIOUS_FILE_BYTES
    {
        prune(&dir);
        return Loaded::Malformed;
    }
    let Ok(bytes) = fs::read(&file) else {
        return Loaded::Malformed;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        prune(&dir);
        return Loaded::Malformed;
    };
    let Ok(record) = serde_json::from_str::<PreviousFile>(&text) else {
        prune(&dir);
        return Loaded::Malformed;
    };
    let sha = crate::util::sha256_hex(record.bytes.as_bytes());
    let before = format!("sha256:{sha}");
    if record.version != VERSION
        || record.profile_path != plan.path.to_string_lossy()
        || record.sha256 != sha
        || record.generation_before != before
    {
        prune(&dir);
        return Loaded::Malformed;
    }
    if expired(&record.written_at) || record.generation_after != current_generation {
        prune(&dir);
        return Loaded::Absent;
    }
    Loaded::Valid(record)
}

fn write_previous(plan: &ProfilePlan, record: &PreviousFile) -> std::result::Result<(), String> {
    let dir = snapshot_dir(plan);
    fs::create_dir_all(&dir)
        .map_err(|error| format!("the previous-version folder could not be created: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let bytes = serde_json::to_vec(record)
        .map_err(|error| format!("the previous version could not be encoded: {error}"))?;
    let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(".{FILE}.orbyn-{}-{nonce}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temp)
        .map_err(|error| format!("the previous version could not be created: {error}"))?;
    let written = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("the previous version could not be written: {error}"));
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, dir.join(FILE)) {
        let _ = fs::remove_file(&temp);
        return Err(format!(
            "the previous version could not be replaced: {error}"
        ));
    }
    #[cfg(unix)]
    if let Ok(handle) = File::open(&dir) {
        let _ = handle.sync_all();
    }
    Ok(())
}

/// Removes the kept snapshot for `plan` (also used when a write starts from an absent file).
pub(crate) fn forget(plan: &ProfilePlan) {
    prune(&snapshot_dir(plan));
}

/// Captures the version a successful write or reset just replaced. Best-effort: a snapshot
/// that cannot be kept never fails or reports the already-committed profile write.
pub(crate) fn remember(plan: &ProfilePlan, before: &RawProfile, after: &RawProfile) {
    if !before.exists {
        forget(plan);
        return;
    }
    let Ok(text) = std::str::from_utf8(&before.bytes) else {
        return;
    };
    if plan.kind.verify(&before.bytes).is_err() {
        return;
    }
    let sha256 = crate::util::sha256_hex(&before.bytes);
    let record = PreviousFile {
        version: VERSION,
        profile_path: plan.path.to_string_lossy().into_owned(),
        written_at: crate::util::now(),
        generation_before: format!("sha256:{sha256}"),
        generation_after: after.generation.clone(),
        bytes: text.to_owned(),
        sha256,
    };
    if let Err(error) = write_previous(plan, &record) {
        tracing::warn!(%error, "could not keep a prior provider profile version");
    }
}

/// Metadata of the restorable prior version for the current file generation, if one is kept.
pub(crate) fn previous_metadata(
    plan: &ProfilePlan,
    current_generation: &str,
) -> Option<ConfigPreviousVersion> {
    match load(plan, current_generation) {
        Loaded::Valid(record) => Some(ConfigPreviousVersion {
            generation: record.generation_after,
            written_at: record.written_at,
            sha256: record.sha256,
        }),
        _ => None,
    }
}

fn no_previous() -> CoreError {
    refused(
        404,
        "no_previous_version",
        "There is no previous version of this profile to restore. It may have expired, or the file changed outside Orbyn since its last save."
            .to_owned(),
        Value::Null,
    )
}

fn previous_unreadable(reason: Option<&str>) -> CoreError {
    let message = match reason {
        Some(reason) => format!(
            "The kept previous version could not be read safely, so nothing was restored. {reason}"
        ),
        None => "The kept previous version could not be read safely, so nothing was restored."
            .to_owned(),
    };
    refused(422, "previous_unreadable", message, Value::Null)
}

/// The value the restored profile file itself would set for `key` (named Codex profile first).
fn file_value(snapshot: &Snapshot, key: &str) -> Option<String> {
    if snapshot.profile_overrides.contains(key) {
        snapshot
            .profile
            .get(key)
            .cloned()
            .or_else(|| snapshot.base.get(key).cloned())
    } else {
        snapshot.profile.get(key).cloned()
    }
}

fn restored_changes(plan: &ProfilePlan, before: &Snapshot, after: &Snapshot) -> Vec<ConfigChange> {
    let mut changes = Vec::new();
    for managed in plan.kind.managed_keys() {
        let key = managed.key;
        let before_value = file_value(before, &key);
        let after_value = file_value(after, &key);
        if before_value == after_value {
            continue;
        }
        changes.push(ConfigChange {
            key: key.clone(),
            before: before_value,
            after: after_value,
            effective_before: effective_value(before, &key, &plan.orbyn_defaults),
            effective_after: effective_value(after, &key, &plan.orbyn_defaults),
        });
    }
    changes
}

/// A restored file may not silently override a managed policy lock that changed since the
/// snapshot was taken. A locked key absent from the restored file stays governed by the lock.
fn check_restored_locks(current: &Snapshot, restored: &Snapshot) -> Result<()> {
    if let Some(reason) = &current.read_only_reason {
        let code = if current.locks_unknown {
            "config_locks_unknown"
        } else {
            "config_read_only"
        };
        return Err(refused(
            409,
            code,
            format!("{reason} Nothing was restored."),
            Value::Null,
        ));
    }
    if current.mcp_locked && current.mcp != restored.mcp {
        let source = current
            .lock_source
            .as_deref()
            .unwrap_or("Codex admin requirements");
        return Err(refused(
            409,
            "config_locked",
            format!(
                "{source} lock `mcp_servers`. Orbyn cannot restore a different value for it here."
            ),
            json!({ "key": "mcp_servers", "locked_by": source }),
        ));
    }
    for (key, locked) in &current.locks {
        if file_value(restored, key).is_some_and(|value| value != *locked) {
            let source = current.lock_source.as_deref().unwrap_or("A managed policy");
            return Err(refused(
                409,
                "config_locked",
                format!(
                    "{source} lock `{key}`. Orbyn cannot restore a different value for it here."
                ),
                json!({ "key": key, "locked_by": source }),
            ));
        }
    }
    Ok(())
}

impl ProfilePlan {
    /// Restores the prior version kept for this profile. Requires the current generation,
    /// refuses a file that changed since it was read, and writes with the same atomic
    /// verify-and-rollback path as an edit. The snapshot is removed after a successful restore.
    pub(crate) fn restore(&self, expected_generation: &str) -> Result<ProviderConfigApplyResult> {
        let _guard = atomic::lock_writes();
        let raw = atomic::read_profile(&self.path).map_err(CoreError::Unsupported)?;
        let current = read_snapshot(self, &raw).map_err(CoreError::Unsupported)?;
        if raw.generation != expected_generation {
            return Err(conflict(&raw.generation, expected_generation));
        }
        let record = match load(self, &raw.generation) {
            Loaded::Valid(record) => record,
            Loaded::Absent => return Err(no_previous()),
            Loaded::Malformed => return Err(previous_unreadable(None)),
        };
        let restored_raw = RawProfile {
            bytes: record.bytes.clone().into_bytes(),
            exists: true,
            generation: format!("sha256:{}", record.sha256),
        };
        let restored = match read_snapshot(self, &restored_raw) {
            Ok(restored) => restored,
            Err(reason) => {
                forget(self);
                return Err(previous_unreadable(Some(&reason)));
            }
        };
        check_restored_locks(&current, &restored)?;
        let prior = raw.exists.then_some(raw.bytes.as_slice());
        let kind = self.kind;
        atomic::write_atomic(&self.path, record.bytes.as_bytes(), prior, |written| {
            kind.verify(written)
        })
        .map_err(|message| refused(500, "config_write_failed", message, Value::Null))?;
        let raw_after = atomic::read_profile(&self.path).map_err(|reason| {
            CoreError::Internal(format!(
                "The restored profile could not be read back: {reason}"
            ))
        })?;
        let snapshot_after = read_snapshot(self, &raw_after).map_err(|reason| {
            CoreError::Internal(format!(
                "The restored profile could not be read back: {reason}"
            ))
        })?;
        forget(self);
        let mcp_changes = mcp::diff(&current.mcp, &restored.mcp);
        Ok(ProviderConfigApplyResult {
            config: build_view(self, &raw_after, &snapshot_after),
            changes: restored_changes(self, &current, &restored),
            unchanged: false,
            prior_generation: Some(raw.generation),
            mcp_changes,
        })
    }
}

#[cfg(test)]
pub(crate) fn snapshot_file(plan: &ProfilePlan) -> PathBuf {
    snapshot_dir(plan).join(FILE)
}
