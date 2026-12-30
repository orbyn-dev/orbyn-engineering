//! Revision-checked file inspection, single-hunk text patching, unified diff
//! generation, atomic write preserving permissions, and safe baseline revert.

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::agents::driver::harness::host_port::{
    DEFAULT_HARNESS_MAX_READ_BYTES, checkout_scope, is_sensitive_path, validate_path_syntax,
};
use crate::governance::approvals::WriteScope;
use crate::project::files::{inside, open_inside, opened_path};
use crate::project::outside_files::reaches_remote;
use crate::util::new_id;

const MAX_PATH_CHARS: usize = 4096;

/// Error returned by file validation, patch preparation, atomic apply, or revert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    Denied(String),
    Failed(String),
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Denied(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for EditError {}

/// Strict v1 JSON arguments for `edit_file`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EditFileArgs {
    pub path: String,
    pub expected_revision: String,
    pub old_text: String,
    pub new_text: String,
}

/// Verified, revision-bound edit ready for approval and atomic application.
#[derive(Clone, Debug)]
pub(super) struct PreparedEdit {
    pub checkout_canonical: PathBuf,
    pub relative_path: String,
    pub original_bytes: Vec<u8>,
    pub updated_bytes: Vec<u8>,
    pub previous_revision: String,
    pub exact_patch_digest_sha256: String,
    pub unified_diff: String,
}

/// Computes the lowercase 64-character SHA-256 hex digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

pub(super) fn parse_edit_file_args(arguments: &serde_json::Value) -> Result<EditFileArgs, String> {
    let args: EditFileArgs = serde_json::from_value(arguments.clone()).map_err(|_| {
        "invalid arguments for edit_file: expected { path, expected_revision, old_text, new_text }"
            .to_owned()
    })?;
    if args.path.is_empty()
        || args.path.chars().count() > MAX_PATH_CHARS
        || args.path.contains('\0')
    {
        return Err("invalid arguments for edit_file: invalid 'path'".into());
    }
    if !is_sha256_hex(&args.expected_revision) {
        return Err("invalid arguments for edit_file: invalid 'expected_revision'".into());
    }
    if args.old_text.is_empty() {
        return Err("invalid arguments for edit_file: empty 'old_text'".into());
    }
    if args.old_text == args.new_text {
        return Err("invalid arguments for edit_file: edit produces no change".into());
    }
    Ok(args)
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

struct VerifiedTarget {
    checkout_canonical: PathBuf,
    full_path: PathBuf,
    relative_path: String,
    bytes: Vec<u8>,
    permissions: std::fs::Permissions,
}

fn verified_rel<'a>(path: &'a Path, canonical_checkout: &Path) -> Result<&'a Path, EditError> {
    let Ok(rel) = path.strip_prefix(canonical_checkout) else {
        return Err(EditError::Denied(
            "path resolves outside the checkout scope".into(),
        ));
    };
    if is_sensitive_path(rel) {
        return Err(EditError::Denied(
            "access to sensitive path is denied".into(),
        ));
    }
    Ok(rel)
}

fn check_size(len: u64, max_bytes: usize) -> Result<(), EditError> {
    if len > max_bytes as u64 {
        return Err(EditError::Denied(format!(
            "file exceeds maximum edit size ({max_bytes} bytes)"
        )));
    }
    Ok(())
}

fn read_verified_regular_file(
    scope: &WriteScope,
    path: &str,
    max_bytes: usize,
) -> Result<VerifiedTarget, EditError> {
    validate_path_syntax(path).map_err(EditError::Denied)?;
    let relative = Path::new(path);
    if is_sensitive_path(relative) {
        return Err(EditError::Denied(
            "access to sensitive path is denied".into(),
        ));
    }
    if reaches_remote(&scope.checkout.join(relative)) {
        return Err(EditError::Denied("remote paths are not permitted".into()));
    }
    let full_path = inside(scope, path)
        .map_err(|_| EditError::Denied("path is outside the checkout scope".into()))?;
    let checkout_canonical = crate::util::canonicalize(&scope.checkout)
        .map_err(|_| EditError::Denied("checkout scope is unavailable".into()))?;
    let sym_meta = match std::fs::symlink_metadata(&full_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(EditError::Denied(
                "file does not exist; implicit creation is not permitted".into(),
            ));
        }
        Err(_) => return Err(EditError::Failed("unable to inspect file".into())),
    };
    if sym_meta.file_type().is_symlink() || !sym_meta.is_file() {
        return Err(EditError::Denied(
            "path must be an existing regular file".into(),
        ));
    }
    let canonical_target = crate::util::canonicalize(&full_path)
        .map_err(|_| EditError::Denied("path resolves outside the checkout scope".into()))?;
    verified_rel(&canonical_target, &checkout_canonical)?;
    check_size(sym_meta.len(), max_bytes)?;

    let (file, opened) = open_inside(scope, path, &full_path)
        .map_err(|_| EditError::Denied("path is outside the checkout scope".into()))?;
    if !opened.is_file() {
        return Err(EditError::Denied(
            "path must be an existing regular file".into(),
        ));
    }
    check_size(opened.len(), max_bytes)?;

    let actual_path = opened_path(&file)
        .and_then(|p| crate::util::canonicalize(&p))
        .map_err(|_| EditError::Denied("path is outside the checkout scope".into()))?;
    if scope.protects(&actual_path) {
        return Err(EditError::Denied(
            "access to sensitive path is denied".into(),
        ));
    }
    let relative_path = verified_rel(&actual_path, &checkout_canonical)?
        .to_string_lossy()
        .replace('\\', "/");
    let mut bytes = Vec::with_capacity(usize::try_from(opened.len()).unwrap_or(0));
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| EditError::Failed("failed to read file".into()))?;
    check_size(bytes.len() as u64, max_bytes)?;

    Ok(VerifiedTarget {
        checkout_canonical,
        full_path: actual_path,
        relative_path,
        bytes,
        permissions: opened.permissions(),
    })
}

pub(super) fn validate_and_prepare_edit(
    scope: &WriteScope,
    args: &EditFileArgs,
    max_bytes: usize,
) -> Result<PreparedEdit, EditError> {
    let target = read_verified_regular_file(scope, &args.path, max_bytes)?;
    if target.bytes.contains(&0) {
        return Err(EditError::Denied("binary files cannot be edited".into()));
    }
    let current_text = std::str::from_utf8(&target.bytes)
        .map_err(|_| EditError::Denied("non-UTF-8 files cannot be edited".into()))?;

    let current_rev = sha256_hex(&target.bytes);
    if current_rev != args.expected_revision {
        return Err(EditError::Denied(format!(
            "file revision mismatch: expected {}, actual {current_rev}",
            args.expected_revision
        )));
    }

    let match_count = current_text.matches(&args.old_text).count();
    if match_count == 0 {
        return Err(EditError::Denied(
            "old_text not found in target file".into(),
        ));
    }
    if match_count > 1 {
        return Err(EditError::Denied(
            "old_text matches multiple locations; provide more context".into(),
        ));
    }

    let updated_text = current_text.replacen(&args.old_text, &args.new_text, 1);
    let updated_bytes = updated_text.as_bytes().to_vec();
    if updated_bytes.len() > max_bytes {
        return Err(EditError::Denied(format!(
            "edited file exceeds maximum size ({max_bytes} bytes)"
        )));
    }

    let resulting_rev = sha256_hex(&updated_bytes);
    let unified_diff = build_unified_diff(&target.relative_path, current_text, &updated_text);
    let patch_payload = serde_json::json!({
        "relative_path": target.relative_path,
        "expected_revision": current_rev,
        "resulting_revision": resulting_rev,
        "old_text": args.old_text,
        "new_text": args.new_text,
    });
    let exact_patch_digest_sha256 = sha256_hex(patch_payload.to_string().as_bytes());

    Ok(PreparedEdit {
        checkout_canonical: target.checkout_canonical,
        relative_path: target.relative_path,
        original_bytes: target.bytes,
        updated_bytes,
        previous_revision: current_rev,
        exact_patch_digest_sha256,
        unified_diff,
    })
}

pub(super) fn apply_verified_edit(
    scope: &WriteScope,
    expected_checkout_canonical: &Path,
    relative_path: &str,
    expected_revision: &str,
    updated_bytes: &[u8],
    max_bytes: usize,
) -> Result<String, EditError> {
    let target = read_verified_regular_file(scope, relative_path, max_bytes)?;
    if target.checkout_canonical != expected_checkout_canonical {
        return Err(EditError::Denied(
            "checkout root changed before apply; edit aborted".into(),
        ));
    }
    let current_rev = sha256_hex(&target.bytes);
    if current_rev != expected_revision {
        return Err(EditError::Denied(
            "file changed externally before apply; edit aborted".into(),
        ));
    }
    atomic_replace_preserving_permissions(&target.full_path, updated_bytes, target.permissions)?;
    Ok(sha256_hex(updated_bytes))
}

/// Safely reverts a previously applied edit back to `original_bytes`, refusing
/// to overwrite if the file's current SHA-256 revision differs from
/// `expected_current_revision` (for example, after an external edit).
pub fn revert_approved_edit(
    checkout: &Path,
    relative_path: &str,
    expected_current_revision: &str,
    original_bytes: &[u8],
) -> Result<String, EditError> {
    if !is_sha256_hex(expected_current_revision) {
        return Err(EditError::Denied(
            "expected_current_revision must be a 64-char lowercase hex SHA-256".into(),
        ));
    }
    let target = read_verified_regular_file(
        &checkout_scope(checkout.to_path_buf()),
        relative_path,
        DEFAULT_HARNESS_MAX_READ_BYTES,
    )?;
    let current_rev = sha256_hex(&target.bytes);
    if current_rev != expected_current_revision {
        return Err(EditError::Denied(
            "file changed externally since edit; revert refused".into(),
        ));
    }
    atomic_replace_preserving_permissions(&target.full_path, original_bytes, target.permissions)?;
    Ok(sha256_hex(original_bytes))
}

fn atomic_replace_preserving_permissions(
    full_path: &Path,
    bytes: &[u8],
    permissions: std::fs::Permissions,
) -> Result<(), EditError> {
    let partial = full_path.with_file_name(format!(".orbyn-edit-{}", new_id()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut staged = opts
        .open(&partial)
        .map_err(|_| EditError::Failed("failed to create staged edit file".into()))?;
    if staged.write_all(bytes).is_err() || staged.sync_all().is_err() {
        drop(staged);
        let _ = std::fs::remove_file(&partial);
        return Err(EditError::Failed("failed to stage edited file".into()));
    }
    drop(staged);
    if std::fs::set_permissions(&partial, permissions).is_err() {
        let _ = std::fs::remove_file(&partial);
        return Err(EditError::Failed(
            "failed to preserve file permissions".into(),
        ));
    }
    if std::fs::rename(&partial, full_path).is_err() {
        let _ = std::fs::remove_file(&partial);
        return Err(EditError::Failed(
            "failed to replace target file atomically".into(),
        ));
    }
    Ok(())
}

/// Renders a deterministic unified diff preview for a single-hunk text edit.
pub(super) fn build_unified_diff(relative_path: &str, before: &str, after: &str) -> String {
    let old_lines: Vec<&str> = before.lines().collect();
    let new_lines: Vec<&str> = after.lines().collect();

    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix < old_lines.len().saturating_sub(prefix)
        && suffix < new_lines.len().saturating_sub(prefix)
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let ctx = 3usize;
    let hunk_old_start = prefix.saturating_sub(ctx);
    let hunk_new_start = prefix.saturating_sub(ctx);
    let hunk_old_end = (old_lines.len() - suffix + ctx).min(old_lines.len());
    let hunk_new_end = (new_lines.len() - suffix + ctx).min(new_lines.len());

    let old_count = hunk_old_end.saturating_sub(hunk_old_start);
    let new_count = hunk_new_end.saturating_sub(hunk_new_start);

    let mut out = format!(
        "--- a/{relative_path}\n+++ b/{relative_path}\n@@ -{},{} +{},{} @@\n",
        hunk_old_start + 1,
        old_count,
        hunk_new_start + 1,
        new_count
    );
    for (prefix_ch, slice) in [
        (' ', &old_lines[hunk_old_start..prefix]),
        ('-', &old_lines[prefix..old_lines.len() - suffix]),
        ('+', &new_lines[prefix..new_lines.len() - suffix]),
        (' ', &old_lines[old_lines.len() - suffix..hunk_old_end]),
    ] {
        for line in slice {
            let _ = writeln!(&mut out, "{prefix_ch}{line}");
        }
    }
    out
}
