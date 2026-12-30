use std::path::{Path, PathBuf};

use orbyn_contracts::{CompatCheckSpec, CompatMatrix};
use sha2::{Digest, Sha256};

use super::plan;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git_hardened, text};
use crate::store::repo_compat::StoredCompatMatrix;

const COMPAT_ENV_SCHEMA: &str = "orbyn-compat-env-v2";
const MIN_TIMEOUT_SECS: u32 = 1;
const MAX_TIMEOUT_SECS: u32 = 600;
const MAX_CHECK_NAME_LEN: usize = 120;
const MAX_COMMAND_ARGS: usize = 64;
const MAX_ARG_LEN: usize = 4096;
const MAX_REF_LEN: usize = 256;

pub(super) struct RepoTarget {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) path: PathBuf,
}

pub(super) fn compat_on(core: &Core) -> Result<()> {
    super::super::on(core)?;
    if core.config.repo_compatibility {
        Ok(())
    } else {
        Err(CoreError::NotFound("repo_compatibility".into()))
    }
}

fn has_control_or_nul(value: &str) -> bool {
    value.bytes().any(|b| b == 0) || value.chars().any(char::is_control)
}

pub(super) fn validate_check(spec: &CompatCheckSpec) -> Result<CompatCheckSpec> {
    let name = spec.name.trim();
    if name.is_empty() || name.len() > MAX_CHECK_NAME_LEN || has_control_or_nul(name) {
        return Err(CoreError::Invalid(
            "Check name must be 1..=120 printable characters.".into(),
        ));
    }
    if spec.command.is_empty() || spec.command.len() > MAX_COMMAND_ARGS {
        return Err(CoreError::Invalid(
            "Compatibility check command must include 1..=64 arguments.".into(),
        ));
    }
    let mut command = Vec::with_capacity(spec.command.len());
    for (idx, arg) in spec.command.iter().enumerate() {
        let trimmed = if idx == 0 { arg.trim() } else { arg.as_str() };
        if (idx == 0 && trimmed.is_empty()) || arg.len() > MAX_ARG_LEN || has_control_or_nul(arg) {
            return Err(CoreError::Invalid(
                "Check command arguments cannot contain control characters or NUL bytes.".into(),
            ));
        }
        command.push(if idx == 0 {
            trimmed.to_owned()
        } else {
            arg.clone()
        });
    }
    if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&spec.timeout_secs) {
        return Err(CoreError::Invalid(format!(
            "Timeout must be between {MIN_TIMEOUT_SECS} and {MAX_TIMEOUT_SECS} seconds."
        )));
    }
    Ok(CompatCheckSpec {
        name: name.to_owned(),
        command,
        timeout_secs: spec.timeout_secs,
        stateful_changes: spec.stateful_changes,
    })
}

pub(super) fn validate_ref(raw: &str, label: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_REF_LEN
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || trimmed.bytes().any(|b| b == 0)
    {
        return Err(CoreError::Invalid(format!(
            "Invalid Git revision '{label}'."
        )));
    }
    Ok(trimmed.to_owned())
}

pub(super) async fn resolve_commit_sha(
    repo_path: &Path,
    repo_name: &str,
    git_ref: &str,
) -> Result<String> {
    let target = format!("{git_ref}^{{commit}}");
    let out = git_hardened(repo_path, &["rev-parse", "--verify", &target])
        .await
        .map_err(|_| {
            CoreError::Invalid(format!(
                "Could not resolve Git revision '{git_ref}' in '{repo_name}'."
            ))
        })?;
    let sha = text(&out).to_ascii_lowercase();
    if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::Invalid(format!(
            "Git revision '{git_ref}' in '{repo_name}' did not resolve to a commit SHA."
        )));
    }
    Ok(sha)
}

pub(super) fn compute_check_fingerprint(spec: &CompatCheckSpec) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"compat-check-v1:");
    hasher.update((spec.command.len() as u64).to_le_bytes());
    for arg in &spec.command {
        hasher.update((arg.len() as u64).to_le_bytes());
        hasher.update(arg.as_bytes());
    }
    hasher.update(spec.timeout_secs.to_le_bytes());
    hasher.update([u8::from(spec.stateful_changes)]);
    hex_digest(&hasher.finalize())
}

pub(super) fn compute_environment_fingerprint(check: &CompatCheckSpec) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"compat-env:");
    hasher.update(std::env::consts::OS.as_bytes());
    hasher.update(b":");
    hasher.update(std::env::consts::ARCH.as_bytes());
    hasher.update(b":");
    hasher.update(COMPAT_ENV_SCHEMA.as_bytes());
    // Resolve before entering a candidate checkout. Track installed tools and external
    // contract scripts without reading arbitrary files named by command arguments.
    let tool = check
        .command
        .first()
        .and_then(|name| crate::host::process::resolve(name));
    let tool_paths = tool.iter().flat_map(|t| {
        [&t.program, &t.path]
            .into_iter()
            .map(PathBuf::as_path)
            .chain(t.prefix.iter().map(Path::new))
    });
    for path in tool_paths
        .chain(check.command.iter().skip(1).map(Path::new))
        .filter(|p| p.is_absolute())
    {
        let bytes = path.as_os_str().as_encoded_bytes();
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
        if let Ok(meta) = path.metadata()
            && meta.is_file()
        {
            hasher.update(meta.len().to_le_bytes());
            if let Ok(modified) = meta.modified()
                && let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH)
            {
                hasher.update(duration.as_nanos().to_le_bytes());
            }
        }
    }
    hex_digest(&hasher.finalize())
}

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(super) fn to_wire_matrix(stored: StoredCompatMatrix) -> CompatMatrix {
    let recommendation = plan::compute_recommendation(&stored.pairs, stored.check.stateful_changes);
    CompatMatrix {
        id: stored.id,
        project_id: stored.project_id,
        service_repo_id: stored.service_repo_id,
        service_repo_name: stored.service_repo_name,
        client_repo_id: stored.client_repo_id,
        client_repo_name: stored.client_repo_name,
        service_current_ref: stored.service_current_ref,
        service_current_sha: stored.service_current_sha,
        service_candidate_ref: stored.service_candidate_ref,
        service_candidate_sha: stored.service_candidate_sha,
        client_current_ref: stored.client_current_ref,
        client_current_sha: stored.client_current_sha,
        client_candidate_ref: stored.client_candidate_ref,
        client_candidate_sha: stored.client_candidate_sha,
        check: stored.check,
        check_fingerprint: stored.check_fingerprint,
        environment_fingerprint: stored.environment_fingerprint,
        generation: stored.generation,
        pairs: stored.pairs,
        recommendation,
        created_at: stored.created_at,
        updated_at: stored.updated_at,
    }
}

impl Core {
    pub(super) fn verify_trusted_git_repo(
        &self,
        project_id: &str,
        repo_id: &str,
    ) -> Result<RepoTarget> {
        let project = self.store.project(project_id)?;
        if repo_id == project.id {
            if !project.is_git || !Path::new(&project.path).join(".git").exists() {
                return Err(CoreError::NotGit(format!(
                    "Repository '{}' is not a Git repository.",
                    project.name
                )));
            }
            if !project.trusted {
                return Err(CoreError::RepoUntrusted(format!(
                    "Trust repository '{}' before using compatibility verification.",
                    project.name
                )));
            }
            return Ok(RepoTarget {
                id: project.id,
                name: project.name,
                path: PathBuf::from(project.path),
            });
        }
        let record = self
            .store
            .repo(project_id, repo_id)?
            .ok_or_else(|| CoreError::NotFound("repository".into()))?;
        if !record.is_git
            || record.clone_state.is_some()
            || !Path::new(&record.path).join(".git").exists()
        {
            return Err(CoreError::NotGit(format!(
                "Repository '{}' is not a Git repository.",
                record.name
            )));
        }
        if !record.trusted {
            return Err(CoreError::RepoUntrusted(format!(
                "Trust repository '{}' before using compatibility verification.",
                record.name
            )));
        }
        Ok(RepoTarget {
            id: record.id,
            name: record.name,
            path: PathBuf::from(record.path),
        })
    }
}
