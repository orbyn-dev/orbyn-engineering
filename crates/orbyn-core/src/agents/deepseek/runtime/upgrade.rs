//! Keeps the Orbyn-owned DeepSeek profile compatible across runtime revisions.
//!
//! All person-visible DeepSeek data lives under <data-dir>/deepseek: dsh-home holds
//! the ACP profile, user overlays and persisted sessions, and profiles-backups holds
//! the profile files an upgrade replaced. On the first resolve of a new runtime
//! revision Orbyn snapshots the profile manifests and overlay, runs the new runtime's
//! version check and a composed-config preflight against the existing DSH_HOME, and
//! only then records the revision as active. When an Orbyn rollback brings back the
//! previous revision, the pre-upgrade profile files are restored (after saving the
//! newer ones) and sessions are left untouched. Normal startup never passes
//! --from-default-profile: the runtime alone initializes or migrates its shipped
//! profile template, preserving user overlays and disabled plugins.
//!
//! Orbyn's own privacy policy overlay (<data-dir>/deepseek/privacy.patch.yml) is
//! written before any probe or preflight and passed to the runtime with --patch by
//! both the launch and the composed-config preflight. It is outside the profile files
//! snapshotted here, so rollback and profile cleanup never remove or restore it; the
//! next resolve rewrites it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{PROFILE, Verified};
use crate::agents::deepseek::runtime;

const STATE_FILE: &str = "state.json";
const BACKUPS_DIR: &str = "profiles-backups";
const BACKUP_META: &str = "backup.json";
/// The profile files Orbyn snapshots: the bundle manifest, the user patch layer
/// (which holds disabled plugins and overrides) and the profile's pnpm settings.
const PROFILE_FILES: &[&str] = &["package.json", "cordis.patch.yml", "pnpm-workspace.yaml"];
const VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_PROBE_OUTPUT: u64 = 8192;
const MAX_STATE_BYTES: u64 = 64 * 1024;

const STATE_PROBLEM: &str =
    "Orbyn's DeepSeek runtime state record is invalid. Repair Orbyn to restore it.";
const COMPATIBILITY_PROBLEM: &str = "The bundled DeepSeek runtime is not compatible with the saved DeepSeek profile. Orbyn kept the previous profile; reinstall the previous Orbyn version or move the DeepSeek profile aside.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RuntimeId {
    commit: String,
    version: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    active: Option<RuntimeId>,
    #[serde(default)]
    previous: Option<RuntimeId>,
    /// Name of the backup folder holding the profile files of the previous active revision.
    #[serde(default)]
    profile_backup: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BackupMeta {
    commit: String,
    files: Vec<String>,
}

struct Probe {
    success: bool,
    stdout: String,
}

/// Runs a runtime probe with a hard time limit. Output is capped and stderr is
/// discarded, so a malformed or hostile runtime cannot flood or leak through a
/// status message.
fn run_bounded(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    env: &[(&str, &str)],
    timeout: Duration,
    capture_stdout: bool,
) -> Result<Probe, String> {
    let mut command = Command::new(program);
    crate::host::child_env::for_engine(&mut command);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(if capture_stdout {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null());
    for (name, value) in env {
        command.env(name, value);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start ({error})"))?;
    let reader = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut bytes = Vec::new();
            let _ = stdout.take(MAX_PROBE_OUTPUT + 1).read_to_end(&mut bytes);
            bytes
        })
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    match status {
        Some(status) => Ok(Probe {
            success: status.success(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
        }),
        None => Err("timed out".to_owned()),
    }
}

fn runtime_env(dsh_home: &Path) -> (PathBuf, Vec<(&'static str, String)>) {
    let agents = dsh_home.join("agents").to_string_lossy().into_owned();
    let home = dsh_home.to_string_lossy().into_owned();
    (
        dsh_home.to_path_buf(),
        vec![("DSH_HOME", home), ("DSH_AGENTS_HOME", agents)],
    )
}

fn cwd_for(dsh_home: &Path) -> PathBuf {
    dsh_home.parent().unwrap_or(dsh_home).to_path_buf()
}

/// The version the bundled runtime reports through --version.
pub(crate) fn probe_version(verified: &Verified, dsh_home: &Path) -> Result<String, String> {
    let (_, env) = runtime_env(dsh_home);
    let env_refs: Vec<(&str, &str)> = env
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let entry = verified.entry.to_string_lossy().into_owned();
    let args = [entry.as_str(), "--version"];
    let probe = run_bounded(
        &verified.node,
        &args,
        &cwd_for(dsh_home),
        &env_refs,
        VERSION_TIMEOUT,
        true,
    )
    .map_err(|_| runtime::DAMAGED_MESSAGE.to_owned())?;
    if !probe.success {
        return Err(runtime::DAMAGED_MESSAGE.to_owned());
    }
    probe
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.trim_start_matches('v').to_owned())
        .ok_or_else(|| runtime::DAMAGED_MESSAGE.to_owned())
}

/// Checks the existing profile composes with the new runtime without booting it.
fn preflight(verified: &Verified, dsh_home: &Path) -> Result<(), String> {
    let dsh_home = dsh_home.to_path_buf();
    let (_, env) = runtime_env(&dsh_home);
    let env_refs: Vec<(&str, &str)> = env
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let entry = verified.entry.to_string_lossy().into_owned();
    let overlay = runtime::policy_patch_path(dsh_home.parent().unwrap_or(dsh_home.as_path()));
    let overlay_text = overlay.to_string_lossy().into_owned();
    let args = [
        entry.as_str(),
        "--profile",
        PROFILE,
        "--patch",
        overlay_text.as_str(),
        "--dump-config",
    ];
    let probe = run_bounded(
        &verified.node,
        &args,
        &cwd_for(&dsh_home),
        &env_refs,
        PREFLIGHT_TIMEOUT,
        false,
    )
    .map_err(|_| COMPATIBILITY_PROBLEM.to_owned())?;
    if !probe.success {
        return Err(COMPATIBILITY_PROBLEM.to_owned());
    }
    Ok(())
}

fn read_state(root: &Path) -> Result<State, String> {
    let path = root.join(STATE_FILE);
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
        Err(_) => return Err(STATE_PROBLEM.to_owned()),
    };
    if !meta.is_file() || meta.len() > MAX_STATE_BYTES {
        return Err(STATE_PROBLEM.to_owned());
    }
    let bytes = std::fs::read(&path).map_err(|_| STATE_PROBLEM.to_owned())?;
    let state: State = serde_json::from_slice(&bytes).map_err(|_| STATE_PROBLEM.to_owned())?;
    if state.schema_version > 1 {
        return Err(STATE_PROBLEM.to_owned());
    }
    if let Some(backup) = &state.profile_backup
        && !backup_name_ok(backup)
    {
        return Err(STATE_PROBLEM.to_owned());
    }
    Ok(state)
}

fn write_state(root: &Path, state: &State) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|_| STATE_PROBLEM.to_owned())?;
    let text = serde_json::to_string_pretty(state).map_err(|_| STATE_PROBLEM.to_owned())?;
    let path = root.join(STATE_FILE);
    let pending = root.join("state.json.tmp");
    std::fs::write(&pending, format!("{text}\n")).map_err(|_| STATE_PROBLEM.to_owned())?;
    std::fs::rename(&pending, &path).map_err(|_| STATE_PROBLEM.to_owned())
}

fn backup_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn profile_file_present(profile: &Path) -> bool {
    PROFILE_FILES
        .iter()
        .any(|name| std::fs::symlink_metadata(profile.join(name)).is_ok_and(|meta| meta.is_file()))
}

fn check_profile_paths(profile: &Path) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(profile)
        && meta.file_type().is_symlink()
    {
        return Err("The saved DeepSeek profile is a symbolic link. Orbyn will not replace it; move it aside and repair Orbyn.".to_owned());
    }
    for name in PROFILE_FILES {
        if let Ok(meta) = std::fs::symlink_metadata(profile.join(name))
            && meta.file_type().is_symlink()
        {
            return Err(format!(
                "The saved DeepSeek profile file {name} is a symbolic link. Move it aside and repair Orbyn."
            ));
        }
    }
    Ok(())
}

/// Copies the profile's manifest files into profiles-backups/<name> and records
/// which files existed, so a rollback can restore exactly that set.
fn snapshot_profile(root: &Path, profile: &Path, name: &str) -> Result<String, String> {
    if !backup_name_ok(name) {
        return Err(STATE_PROBLEM.to_owned());
    }
    check_profile_paths(profile)?;
    let dir = root.join(BACKUPS_DIR).join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|_| STATE_PROBLEM.to_owned())?;
    }
    std::fs::create_dir_all(&dir).map_err(|_| STATE_PROBLEM.to_owned())?;
    let mut files = Vec::new();
    for file in PROFILE_FILES {
        let source = profile.join(file);
        if source.is_file() {
            std::fs::copy(&source, dir.join(file)).map_err(|_| STATE_PROBLEM.to_owned())?;
            files.push((*file).to_owned());
        }
    }
    let meta = BackupMeta {
        commit: name.to_owned(),
        files,
    };
    let text = serde_json::to_string_pretty(&meta).map_err(|_| STATE_PROBLEM.to_owned())?;
    std::fs::write(dir.join(BACKUP_META), format!("{text}\n"))
        .map_err(|_| STATE_PROBLEM.to_owned())?;
    Ok(name.to_owned())
}

/// Restores the manifest files recorded in profiles-backups/<name>, removing any
/// manifest file that did not exist when the backup was taken. Other profile
/// content (installed plugins, node_modules) and sessions are not touched.
fn restore_profile(root: &Path, profile: &Path, name: &str) -> Result<(), String> {
    if !backup_name_ok(name) {
        return Err(STATE_PROBLEM.to_owned());
    }
    let dir = root.join(BACKUPS_DIR).join(name);
    let meta_path = dir.join(BACKUP_META);
    let bytes = std::fs::read(&meta_path).map_err(|_| STATE_PROBLEM.to_owned())?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(STATE_PROBLEM.to_owned());
    }
    let meta: BackupMeta = serde_json::from_slice(&bytes).map_err(|_| STATE_PROBLEM.to_owned())?;
    check_profile_paths(profile)?;
    std::fs::create_dir_all(profile).map_err(|_| STATE_PROBLEM.to_owned())?;
    for file in PROFILE_FILES {
        let target = profile.join(file);
        if meta.files.iter().any(|saved| saved == file) {
            std::fs::copy(dir.join(file), &target).map_err(|_| STATE_PROBLEM.to_owned())?;
        } else if target.exists() {
            std::fs::remove_file(&target).map_err(|_| STATE_PROBLEM.to_owned())?;
        }
    }
    Ok(())
}

/// Brings the Orbyn-owned DSH_HOME to the runtime revision, or reports the first
/// failing step without changing the recorded active revision.
pub fn ensure(data_dir: &Path, verified: &Verified) -> Result<(), String> {
    ensure_against(data_dir, verified, &|verified, dsh_home| {
        preflight(verified, dsh_home)
    })
}

/// The same state machine with an injectable preflight, so tests can simulate a
/// runtime that cannot compose the saved profile without building DeepSeek.
pub(crate) fn ensure_against(
    data_dir: &Path,
    verified: &Verified,
    preflight: &dyn Fn(&Verified, &Path) -> Result<(), String>,
) -> Result<(), String> {
    let root = data_dir.join(runtime::RUNTIME_DIR_NAME);
    let dsh_home = root.join("dsh-home");
    let profile = dsh_home.join("profiles").join(PROFILE);
    std::fs::create_dir_all(&root).map_err(|_| STATE_PROBLEM.to_owned())?;
    // Orbyn's privacy overlay is part of the launch contract: write it before the
    // version probe and the composed-config preflight, and fail closed if it cannot
    // be written. A missing or altered overlay is restored here on every resolve.
    runtime::ensure_policy_overlay(&root)?;
    let current = RuntimeId {
        commit: verified.manifest.upstream.commit.clone(),
        version: verified.manifest.upstream.version.clone(),
    };
    let mut state = read_state(&root)?;
    if state.schema_version != 0 && state.schema_version != 1 {
        return Err(STATE_PROBLEM.to_owned());
    }
    state.schema_version = 1;
    if state.active.as_ref() == Some(&current) {
        return Ok(());
    }

    // The runtime must start and report the version its manifest names before it
    // can be recorded active or allowed to touch the profile.
    let reported = probe_version(verified, &dsh_home)?;
    if reported != current.version {
        return Err(format!(
            "Orbyn's bundled DeepSeek runtime reported version {reported}, not the pinned {}. Repair Orbyn to restore it.",
            current.version
        ));
    }
    let Some(previous) = state.active.clone() else {
        // First use: a fresh DSH_HOME initializes its shipped profile on boot; an
        // already saved profile is snapshotted and composed with this runtime before
        // it is recorded, and put back if the preflight fails.
        if profile_file_present(&profile) {
            let backup = snapshot_profile(&root, &profile, "first-use")?;
            if let Err(problem) = preflight(verified, &dsh_home) {
                let _ = restore_profile(&root, &profile, &backup);
                return Err(problem);
            }
        }
        state.active = Some(current);
        return write_state(&root, &state);
    };
    if previous.commit == current.commit {
        state.active = Some(current);
        return write_state(&root, &state);
    }
    let rollback = state
        .previous
        .as_ref()
        .is_some_and(|old| old.commit == current.commit)
        && state.profile_backup.as_deref() == Some(current.commit.as_str());
    if rollback {
        let saved_newer = format!("rolled-back-{}", previous.commit);
        snapshot_profile(&root, &profile, &saved_newer)?;
        restore_profile(&root, &profile, &current.commit)?;
        if let Err(problem) = preflight(verified, &dsh_home) {
            // A rollback that cannot compose the old profile loses nothing: put the newer one back.
            let _ = restore_profile(&root, &profile, &saved_newer);
            return Err(problem);
        }
        state.active = Some(current);
        state.previous = None;
        state.profile_backup = None;
        return write_state(&root, &state);
    }
    // An upgrade or any other revision switch: snapshot the profile first, then
    // check the new runtime can compose it before recording it active.
    let existing = profile_file_present(&profile);
    let backup = if existing {
        Some(snapshot_profile(&root, &profile, &previous.commit)?)
    } else {
        None
    };
    if existing && let Err(problem) = preflight(verified, &dsh_home) {
        if let Some(name) = &backup {
            let _ = restore_profile(&root, &profile, name);
        }
        return Err(problem);
    }
    state.active = Some(current);
    state.previous = Some(previous);
    state.profile_backup = backup;
    write_state(&root, &state)
}
