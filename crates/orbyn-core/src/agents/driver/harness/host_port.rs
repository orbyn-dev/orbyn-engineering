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

/// Shared harness audit entry builder for read-only, edit, and verification host ports.
pub(super) struct HarnessAudit<'a> {
    pub(super) action: String,
    pub(super) target: &'a str,
    pub(super) decision: PolicyEffect,
    pub(super) thread_id: &'a str,
    pub(super) run_id: &'a str,
    pub(super) detail: serde_json::Value,
}

pub(super) fn append_harness_audit(store: &Store, entry: HarnessAudit<'_>) -> Result<(), ()> {
    let record = AuditRecord {
        actor: "harness".into(),
        action: entry.action,
        target: entry.target.to_owned(),
        decision: Some(entry.decision),
        source: "orbyn-harness".into(),
        thread_id: Some(entry.thread_id.to_owned()),
        run_id: Some(entry.run_id.to_owned()),
        detail: entry.detail,
    };
    store.append_audit(&record).map(|_| ()).map_err(|_| ())
}

pub(super) fn record_tool_audit(
    store: &Store,
    thread_id: &str,
    run_id: &str,
    proposal: &ToolProposal,
    target: &str,
    decision: PolicyEffect,
    extra: serde_json::Value,
) -> Result<(), ToolOutcome> {
    let mut detail = json!({
        "call_id": proposal.call_id,
        "tool": proposal.name,
        "target": target,
    });
    if let (Some(base), Some(extra_map)) = (detail.as_object_mut(), extra.as_object()) {
        for (k, v) in extra_map {
            base.insert(k.clone(), v.clone());
        }
    }
    append_harness_audit(
        store,
        HarnessAudit {
            action: format!("harness.tool.{}", proposal.name),
            target,
            decision,
            thread_id,
            run_id,
            detail,
        },
    )
    .map_err(|()| ToolOutcome::Failed {
        reason: "failed to record tool audit entry".into(),
    })
}

pub(super) fn audit_and_deny_tool(
    store: &Store,
    thread_id: &str,
    run_id: &str,
    proposal: &ToolProposal,
    target: &str,
    reason: String,
) -> ToolOutcome {
    if let Err(err) = record_tool_audit(
        store,
        thread_id,
        run_id,
        proposal,
        target,
        PolicyEffect::Deny,
        json!({ "reason": reason }),
    ) {
        return err;
    }
    ToolOutcome::Denied { reason }
}

/// Governed, run-scoped `HostPort` that permits only scoped UTF-8 reads inside `checkout`
/// and explicitly denies all write or unknown tool calls without prompting.
pub struct ReadOnlyHostPort {
    store: Arc<Store>,
    project_id: String,
    run_id: String,
    thread_id: String,
    pub(super) scope: WriteScope,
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
            scope: checkout_scope(checkout),
            max_read_bytes: DEFAULT_HARNESS_MAX_READ_BYTES,
        }
    }

    pub(super) fn with_data_dir(mut self, data_dir: Option<PathBuf>) -> Self {
        self.scope.data_dir = data_dir;
        self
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
        let extra = match reason {
            Some(reason) => json!({ "reason": reason }),
            None => json!({}),
        };
        record_tool_audit(
            &self.store,
            &self.thread_id,
            &self.run_id,
            proposal,
            target,
            decision,
            extra,
        )
    }

    fn audit_and_deny(&self, proposal: &ToolProposal, target: &str, reason: String) -> ToolOutcome {
        audit_and_deny_tool(
            &self.store,
            &self.thread_id,
            &self.run_id,
            proposal,
            target,
            reason,
        )
    }

    async fn execute_read_file(&self, proposal: &ToolProposal) -> ToolOutcome {
        let path = match parse_read_file_path(&proposal.arguments) {
            Ok(path) => path.to_owned(),
            Err(reason) => return self.audit_and_deny(proposal, &proposal.name, reason),
        };

        let scope = self.scope.clone();
        let max_read_bytes = self.max_read_bytes;
        let path_for_io = path.clone();
        let read_result = tokio::task::spawn_blocking(move || {
            validate_and_read_file(&scope, &path_for_io, max_read_bytes)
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
    pub(super) async fn verify_run_scope(&self) -> Result<(), String> {
        match self.store.run(&self.run_id) {
            Ok(run) if !run.state.is_terminal() && run.thread_id == self.thread_id => {}
            _ => return Err("run is no longer active".into()),
        }

        let thread_ok = match self.store.thread(&self.thread_id) {
            Ok(thread) if thread.project_id == self.project_id => {
                let checkout = self.scope.checkout.clone();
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
            return Err("checkout does not match thread scope".into());
        }

        match self.store.project(&self.project_id) {
            Ok(project) if project.trusted => Ok(()),
            _ => Err("project is not trusted".into()),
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

        if let Err(reason) = self.verify_run_scope().await {
            return self.audit_and_deny(&proposal, &target, reason);
        }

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

pub(super) fn checkout_scope(checkout: PathBuf) -> WriteScope {
    WriteScope {
        engine_cwd: checkout.clone(),
        checkout,
        excluded: Vec::new(),
        data_dir: None,
    }
}

fn validate_and_read_file(
    scope: &WriteScope,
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

    let candidate = scope.checkout.join(relative);
    if reaches_remote(&candidate) {
        return Err(ReadFileError::Denied(
            "remote paths are not permitted".into(),
        ));
    }

    let full_path = inside(scope, path)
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

    let (file, opened) = open_inside(scope, path, &full_path)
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
    if is_sensitive_path(actual_rel) || scope.protects(&actual_path) {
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
pub(super) fn validate_path_syntax(path: &str) -> Result<(), String> {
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
