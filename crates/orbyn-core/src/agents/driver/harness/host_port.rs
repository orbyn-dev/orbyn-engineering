//! Run-scoped, read-only `HostPort` enforcing trust, scope, sensitivity, size, and audit rules.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::PolicyEffect;
use orbyn_harness::{HostPort, ToolOutcome, ToolProposal};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::governance::approvals::WriteScope;
use crate::project::files::{inside, names_git, open_inside, opened_path};
use crate::project::outside_files::reaches_remote;
use crate::store::{AuditRecord, Store};
use crate::util::primitives::run_types::is_protected_name;

/// Default maximum bytes `ReadOnlyHostPort` will read from a single file (4 MiB).
pub const DEFAULT_HARNESS_MAX_READ_BYTES: usize = 4 * 1024 * 1024;
const MAX_PATH_CHARS: usize = 4096;

enum ReadFileError {
    Denied(String),
    Failed(String),
}

/// Governed, run-scoped `HostPort` that permits only scoped UTF-8 reads inside `checkout`
/// and explicitly denies all write or unknown tool calls without prompting.
pub struct ReadOnlyHostPort {
    store: Arc<Store>,
    project_id: String,
    run_id: String,
    thread_id: String,
    checkout: PathBuf,
    max_read_bytes: usize,
}

impl ReadOnlyHostPort {
    pub fn new(
        store: Arc<Store>,
        project_id: String,
        run_id: String,
        thread_id: String,
        checkout: PathBuf,
    ) -> Self {
        Self {
            store,
            project_id,
            run_id,
            thread_id,
            checkout,
            max_read_bytes: DEFAULT_HARNESS_MAX_READ_BYTES,
        }
    }

    pub fn with_max_read_bytes(mut self, max_read_bytes: usize) -> Self {
        self.max_read_bytes = max_read_bytes;
        self
    }

    fn record_audit(
        &self,
        proposal: &ToolProposal,
        target: &str,
        decision: PolicyEffect,
        reason: Option<&str>,
    ) -> Result<(), ToolOutcome> {
        let mut detail = json!({
            "call_id": proposal.call_id,
            "tool": proposal.name,
            "target": target,
        });
        if let Some(reason) = reason {
            detail["reason"] = json!(reason);
        }
        let record = AuditRecord {
            actor: "harness".into(),
            action: format!("harness.tool.{}", proposal.name),
            target: target.to_owned(),
            decision: Some(decision),
            source: "orbyn-harness".into(),
            thread_id: Some(self.thread_id.clone()),
            run_id: Some(self.run_id.clone()),
            detail,
        };
        self.store
            .append_audit(&record)
            .map_err(|_| ToolOutcome::Failed {
                reason: "failed to record tool audit entry".into(),
            })?;
        Ok(())
    }

    fn audit_and_deny(&self, proposal: &ToolProposal, target: &str, reason: String) -> ToolOutcome {
        if let Err(err) = self.record_audit(proposal, target, PolicyEffect::Deny, Some(&reason)) {
            return err;
        }
        ToolOutcome::Denied { reason }
    }

    async fn execute_read_file(&self, proposal: &ToolProposal) -> ToolOutcome {
        let path = match parse_read_file_path(&proposal.arguments) {
            Ok(path) => path.to_owned(),
            Err(reason) => return self.audit_and_deny(proposal, &proposal.name, reason),
        };

        let checkout = self.checkout.clone();
        let max_read_bytes = self.max_read_bytes;
        let path_for_io = path.clone();
        let read_result = tokio::task::spawn_blocking(move || {
            validate_and_read_file(&checkout, &path_for_io, max_read_bytes)
        })
        .await;

        match read_result {
            Ok(Ok(content)) => {
                if let Err(err) = self.record_audit(proposal, &path, PolicyEffect::Allow, None) {
                    return err;
                }
                ToolOutcome::Completed {
                    content,
                    truncated: false,
                }
            }
            Ok(Err(ReadFileError::Denied(reason))) => self.audit_and_deny(proposal, &path, reason),
            Ok(Err(ReadFileError::Failed(reason))) => {
                if let Err(err) =
                    self.record_audit(proposal, &path, PolicyEffect::Deny, Some(&reason))
                {
                    return err;
                }
                ToolOutcome::Failed { reason }
            }
            Err(_) => {
                let reason = "file read task failed".to_owned();
                if let Err(err) =
                    self.record_audit(proposal, &path, PolicyEffect::Deny, Some(&reason))
                {
                    return err;
                }
                ToolOutcome::Failed { reason }
            }
        }
    }
}

#[async_trait]
impl HostPort for ReadOnlyHostPort {
    async fn execute_tool(&self, proposal: ToolProposal, cancel: CancellationToken) -> ToolOutcome {
        if cancel.is_cancelled() {
            return ToolOutcome::Cancelled;
        }

        let target = proposal
            .arguments
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&proposal.name)
            .to_owned();

        // 1. Verify run is still active/open and belongs to this thread.
        match self.store.run(&self.run_id) {
            Ok(run) if !run.state.is_terminal() && run.thread_id == self.thread_id => {}
            _ => {
                return self.audit_and_deny(&proposal, &target, "run is no longer active".into());
            }
        }

        // 2. Verify thread belongs to project_id and checkout matches canonical thread.cwd.
        let thread_ok = match self.store.thread(&self.thread_id) {
            Ok(thread) if thread.project_id == self.project_id => {
                let checkout = self.checkout.clone();
                let thread_cwd = PathBuf::from(thread.cwd);
                tokio::task::spawn_blocking(move || {
                    matches!(
                        (
                            crate::util::canonicalize(&checkout),
                            crate::util::canonicalize(&thread_cwd),
                        ),
                        (Ok(left), Ok(right)) if left == right
                    )
                })
                .await
                .unwrap_or(false)
            }
            _ => false,
        };
        if !thread_ok {
            return self.audit_and_deny(
                &proposal,
                &target,
                "checkout does not match thread scope".into(),
            );
        }

        // 3. Verify project is trusted.
        match self.store.project(&self.project_id) {
            Ok(project) if project.trusted => {}
            _ => {
                return self.audit_and_deny(&proposal, &target, "project is not trusted".into());
            }
        }

        // 4. Dispatch strictly by tool name (each branch writes exactly one audit row).
        match proposal.name.as_str() {
            "read_file" => self.execute_read_file(&proposal).await,
            "edit_file" | "write_file" | "delete_file" | "apply_patch" => self.audit_and_deny(
                &proposal,
                &target,
                "write operations are not enabled in read-only mode".into(),
            ),
            _ => self.audit_and_deny(
                &proposal,
                &proposal.name,
                format!("unknown tool: {}", proposal.name),
            ),
        }
    }
}

fn validate_and_read_file(
    checkout: &Path,
    path: &str,
    max_read_bytes: usize,
) -> Result<String, ReadFileError> {
    validate_path_syntax(path).map_err(ReadFileError::Denied)?;

    let relative = Path::new(path);
    if is_sensitive_path(relative) {
        return Err(ReadFileError::Denied(
            "access to sensitive path is denied".into(),
        ));
    }

    let scope = WriteScope {
        checkout: checkout.to_path_buf(),
        engine_cwd: checkout.to_path_buf(),
        excluded: Vec::new(),
        data_dir: None,
    };

    let candidate = scope.checkout.join(relative);
    if reaches_remote(&candidate) {
        return Err(ReadFileError::Denied(
            "remote paths are not permitted".into(),
        ));
    }

    let full_path = inside(&scope, path)
        .map_err(|_| ReadFileError::Denied("path is outside the checkout scope".into()))?;

    let canonical_checkout = crate::util::canonicalize(&scope.checkout)
        .map_err(|_| ReadFileError::Denied("checkout scope is unavailable".into()))?;

    if let Ok(canonical_target) = crate::util::canonicalize(&full_path) {
        let Ok(canonical_rel) = canonical_target.strip_prefix(&canonical_checkout) else {
            return Err(ReadFileError::Denied(
                "path resolves outside the checkout scope".into(),
            ));
        };
        if is_sensitive_path(canonical_rel) {
            return Err(ReadFileError::Denied(
                "access to sensitive path is denied".into(),
            ));
        }
    }

    let meta = match std::fs::metadata(&full_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(ReadFileError::Failed("file not found".into()));
        }
        Err(_) => return Err(ReadFileError::Failed("unable to inspect file".into())),
    };
    if !meta.is_file() {
        return Err(ReadFileError::Denied("path is not a regular file".into()));
    }
    let cap = max_read_bytes as u64;
    if meta.len() > cap {
        return Err(ReadFileError::Denied(format!(
            "file exceeds maximum read size ({max_read_bytes} bytes)"
        )));
    }

    let (file, opened) = open_inside(&scope, path, &full_path)
        .map_err(|_| ReadFileError::Denied("path is outside the checkout scope".into()))?;
    if opened.len() > cap {
        return Err(ReadFileError::Denied(format!(
            "file exceeds maximum read size ({max_read_bytes} bytes)"
        )));
    }

    let actual_path = opened_path(&file)
        .and_then(|p| crate::util::canonicalize(&p))
        .map_err(|_| ReadFileError::Denied("path is outside the checkout scope".into()))?;
    let Ok(actual_rel) = actual_path.strip_prefix(&canonical_checkout) else {
        return Err(ReadFileError::Denied(
            "path resolves outside the checkout scope".into(),
        ));
    };
    if is_sensitive_path(actual_rel) {
        return Err(ReadFileError::Denied(
            "access to sensitive path is denied".into(),
        ));
    }

    let mut bytes = Vec::with_capacity(usize::try_from(opened.len()).unwrap_or(0));
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ReadFileError::Failed("failed to read file".into()))?;
    if bytes.len() > max_read_bytes {
        return Err(ReadFileError::Denied(format!(
            "file exceeds maximum read size ({max_read_bytes} bytes)"
        )));
    }
    if bytes.contains(&0) {
        return Err(ReadFileError::Denied("binary files cannot be read".into()));
    }
    String::from_utf8(bytes)
        .map_err(|_| ReadFileError::Denied("non-UTF-8 files cannot be read".into()))
}

fn parse_read_file_path(arguments: &serde_json::Value) -> Result<&str, String> {
    let obj = arguments
        .as_object()
        .ok_or_else(|| "invalid arguments for read_file: expected JSON object".to_owned())?;
    let path = obj
        .get("path")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            "invalid arguments for read_file: expected non-empty string field 'path'".to_owned()
        })?;
    if path.is_empty() || path.chars().count() > MAX_PATH_CHARS || path.contains('\0') {
        return Err(
            "invalid arguments for read_file: expected non-empty string field 'path'".to_owned(),
        );
    }
    Ok(path)
}

/// Rejects absolute paths, Windows drive prefixes/rooted paths (`C:foo`, `\Windows`),
/// NTFS Alternate Data Streams (`:`), and trailing dots/spaces on segments.
fn validate_path_syntax(path: &str) -> Result<(), String> {
    if path.contains(':') {
        return Err("path contains forbidden character ':'".into());
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err("path must be relative to the checkout".into());
    }
    let as_path = Path::new(path);
    if as_path.is_absolute() {
        return Err("path must be relative to the checkout".into());
    }
    for component in as_path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                return Err("path must be relative to the checkout".into());
            }
            Component::ParentDir | Component::CurDir | Component::Normal(_) => {}
        }
    }
    for segment in path.split(['/', '\\']) {
        if segment.is_empty() || segment == "." || segment == ".." {
            continue;
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return Err("path segment has forbidden trailing dot or space".into());
        }
    }
    Ok(())
}

/// True when any component of `path` names `.git`, `.env*`, credential/key directories,
/// private key files, or protected Orbyn account files.
pub(crate) fn is_sensitive_path(path: &Path) -> bool {
    if names_git(path) {
        return true;
    }
    for component in path.components() {
        let Component::Normal(os_name) = component else {
            continue;
        };
        let raw = os_name.to_string_lossy();
        for part in raw.split(['/', '\\']) {
            let trimmed = part.trim_end_matches(['.', ' ']);
            let lower = trimmed.to_ascii_lowercase();
            if lower == ".env"
                || lower.starts_with(".env.")
                || matches!(lower.as_str(), ".ssh" | ".gnupg" | ".aws" | ".netrc")
                || matches!(
                    lower.as_str(),
                    "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa"
                )
                || is_protected_name(&lower)
            {
                return true;
            }
            if let Some(ext) = Path::new(&lower).extension().and_then(|e| e.to_str())
                && matches!(ext, "pem" | "key" | "p12" | "pfx" | "jks")
            {
                return true;
            }
        }
    }
    false
}
