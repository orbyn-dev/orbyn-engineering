//! Scoped child-worker `HostPort` enforcing isolated-checkout confinement,
//! write-path boundaries, revision-checked approval-gated edits, parent
//! verification profiles, and zero nested Crew delegation.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use orbyn_harness::{HostPort, ToolOutcome, ToolProposal};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::coding::{DriverCommandApprovalGate, DriverEditApprovalGate};
use super::crew::{DELEGATE_CREW_TOOL_NAME, DelegatedTaskKind, DelegatedTaskSpec};
use super::crew_worker::NativeWorkerEnv;
use crate::agents::driver::harness::crew_delegation::normalize_repo_path;
use crate::agents::driver::harness::edit_host::{
    ApprovalDecision, EditApprovalGate, EditGrantBinding, sha256_hex,
};
use crate::agents::driver::harness::host_port::DEFAULT_HARNESS_MAX_READ_BYTES;
use crate::agents::driver::harness::verify_cmd::{BoundedVerificationHost, VerificationOutcome};

fn deny(msg: impl Into<String>) -> ToolOutcome {
    ToolOutcome::Denied { reason: msg.into() }
}
fn fail(msg: impl Into<String>) -> ToolOutcome {
    ToolOutcome::Failed { reason: msg.into() }
}

fn path_within(rel: &str, allowed: &[String]) -> bool {
    allowed
        .iter()
        .filter_map(|p| normalize_repo_path(p))
        .any(|r| r == "." || rel == r || rel.starts_with(&format!("{r}/")))
}

#[derive(Default)]
pub(super) struct WorkerState {
    pub modified: Mutex<BTreeSet<String>>,
    pub bases: Mutex<BTreeMap<String, Option<String>>>,
    pub verify_failed: AtomicBool,
    pub verify_ran: AtomicBool,
}

pub(super) struct ScopedWorkerHost {
    pub env: NativeWorkerEnv,
    pub parent_run_id: String,
    pub spec: DelegatedTaskSpec,
    pub worker_checkout: PathBuf,
    pub state: Arc<WorkerState>,
}

impl ScopedWorkerHost {
    fn ensure_active(&self) -> Result<(), ToolOutcome> {
        match self.env.store.run(&self.parent_run_id) {
            Ok(r) if !r.state.is_terminal() && r.thread_id == self.env.thread_id => Ok(()),
            _ => Err(deny("parent run is no longer active")),
        }
    }

    fn confine(&self, raw: &str) -> Result<(String, PathBuf), ToolOutcome> {
        let norm = normalize_repo_path(raw).ok_or_else(|| deny(format!("invalid path '{raw}'")))?;
        let root = crate::util::canonicalize(&self.worker_checkout)
            .map_err(|e| deny(format!("canonicalize: {e}")))?;
        let target = crate::util::canonicalize(&self.worker_checkout.join(&norm))
            .map_err(|e| deny(format!("resolve '{norm}': {e}")))?;
        if !target.starts_with(&root) {
            return Err(deny(format!("path '{norm}' escapes isolated checkout")));
        }
        if self.env.data_dir.as_deref().is_some_and(|data| {
            crate::governance::protected_files::is_protected(data, &target)
                || crate::governance::protected_files::is_protected(
                    data,
                    &self.env.parent_checkout.join(&norm),
                )
        }) {
            return Err(deny("access to protected files is denied"));
        }
        Ok((norm, target))
    }

    fn try_read(&self, p: &ToolProposal) -> Result<ToolOutcome, ToolOutcome> {
        self.ensure_active()?;
        let raw = p
            .arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| deny("missing 'path'"))?;
        let (norm, target) = self.confine(raw)?;
        let bytes = std::fs::read(&target).map_err(|_| fail(format!("read '{norm}' failed")))?;
        let truncated = bytes.len() > DEFAULT_HARNESS_MAX_READ_BYTES;
        let slice = if truncated {
            &bytes[..DEFAULT_HARNESS_MAX_READ_BYTES]
        } else {
            &bytes[..]
        };
        let content =
            std::str::from_utf8(slice).map_err(|_| fail(format!("'{norm}' not UTF-8")))?;
        let rev = sha256_hex(content.as_bytes());
        Ok(ToolOutcome::Completed {
            content: json!({"path": norm, "revision": rev, "content": content}).to_string(),
            truncated,
        })
    }

    async fn try_edit(
        &self,
        p: &ToolProposal,
        cancel: CancellationToken,
    ) -> Result<ToolOutcome, ToolOutcome> {
        if !matches!(self.spec.kind, DelegatedTaskKind::Edit) {
            return Err(deny("edit_file not permitted for non-edit worker"));
        }
        self.ensure_active()?;
        let s = |k| p.arguments.get(k).and_then(Value::as_str);
        let (Some(raw), Some(exp), Some(old), Some(new)) = (
            s("path"),
            s("expected_revision"),
            s("old_text"),
            s("new_text"),
        ) else {
            return Err(deny("missing edit_file args"));
        };
        let scoped = normalize_repo_path(raw)
            .filter(|x| path_within(x, &self.spec.proposal.allowed_write_paths))
            .ok_or_else(|| {
                deny(format!(
                    "'{raw}' outside worker '{}' scope",
                    self.spec.proposal.task_id
                ))
            })?;
        let (norm, target) = self.confine(&scoped)?;
        let bytes = std::fs::read(&target).map_err(|_| fail(format!("read '{norm}' failed")))?;
        let cur_rev = sha256_hex(&bytes);
        if cur_rev != exp {
            return Err(fail(format!("stale revision for '{norm}'")));
        }
        let text = String::from_utf8(bytes).map_err(|_| fail(format!("'{norm}' not UTF-8")))?;
        if text.matches(old).count() != 1 {
            return Err(fail(format!("old_text must match uniquely in '{norm}'")));
        }
        let updated = text.replacen(old, new, 1);
        let diff = format!("--- a/{norm}\n+++ b/{norm}\n-{old}\n+{new}\n");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let parent_canon = crate::util::canonicalize(&self.env.parent_checkout)
            .map_err(|e| fail(format!("canonicalize parent: {e}")))?;
        let binding = EditGrantBinding {
            run_id: self.parent_run_id.clone(),
            step_index: 0,
            call_id: format!("crew:{}:{}", self.spec.proposal.task_id, p.call_id),
            thread_id: self.env.thread_id.clone(),
            project_id: self.env.project_id.clone(),
            checkout_canonical: parent_canon,
            relative_path: norm.clone(),
            expected_input_revision_sha256: cur_rev,
            exact_patch_digest_sha256: sha256_hex(diff.as_bytes()),
            expires_at_unix_secs: now.saturating_add(300),
        };
        let gate = DriverEditApprovalGate::new(self.env.events.clone());
        match gate.request_approval(&binding, &diff, cancel).await {
            ApprovalDecision::Approved(tok) if tok.binding_digest == binding.binding_digest() => {}
            ApprovalDecision::Approved(_) => return Err(deny("approval token binding mismatch")),
            ApprovalDecision::Denied(reason) => return Err(deny(reason)),
            ApprovalDecision::Expired => return Err(deny("approval grant expired")),
            ApprovalDecision::Cancelled => return Ok(ToolOutcome::Cancelled),
        }
        if let Ok(mut g) = self.state.bases.lock() {
            g.entry(norm.clone()).or_insert_with(|| {
                std::fs::read(self.env.parent_checkout.join(&norm))
                    .ok()
                    .map(|b| sha256_hex(&b))
            });
        }
        let rev = sha256_hex(updated.as_bytes());
        std::fs::write(&target, updated.as_bytes())
            .map_err(|_| fail(format!("write '{norm}' failed")))?;
        if let Ok(mut g) = self.state.modified.lock() {
            g.insert(norm.clone());
        }
        Ok(ToolOutcome::Completed {
            content: json!({"path": norm, "revision": rev, "applied": true}).to_string(),
            truncated: false,
        })
    }

    async fn run_verify(&self, p: ToolProposal, cancel: CancellationToken) -> ToolOutcome {
        if !matches!(self.spec.kind, DelegatedTaskKind::Verify) {
            return deny("run_verification not permitted for non-verify worker");
        }
        let Some(pid) = p
            .arguments
            .get("profile_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return deny("missing profile_id");
        };
        if self.spec.verify_profile_id.as_deref() != Some(pid) {
            return deny(format!("profile '{pid}' not authorized"));
        }
        self.state.verify_ran.store(true, Ordering::SeqCst);
        let mut vh = BoundedVerificationHost::new(
            Arc::clone(&self.env.store),
            self.env.coding_policy.confinement.clone(),
            Arc::new(DriverCommandApprovalGate::new(
                self.env.events.clone(),
                &self.env.verification_profiles,
            )),
        )
        .with_commands_enabled(self.env.coding_policy.verify_enabled)
        .with_profiles(self.env.verification_profiles.iter().cloned());
        if let Some(dir) = &self.env.data_dir {
            vh = vh.with_data_dir(dir.clone());
        }
        let cid = format!("crew:{}:{}", self.spec.proposal.task_id, p.call_id);
        let out = vh
            .run_verification(
                &self.parent_run_id,
                &self.env.thread_id,
                &self.env.project_id,
                &self.env.parent_checkout,
                0,
                &cid,
                pid,
                cancel,
            )
            .await;
        if !matches!(
            out,
            VerificationOutcome::Passed { .. } | VerificationOutcome::Cancelled { .. }
        ) {
            self.state.verify_failed.store(true, Ordering::SeqCst);
        }
        match out {
            VerificationOutcome::Passed { exit_code, stdout, stderr, truncated } => ToolOutcome::Completed {
                content: json!({"status": "passed", "exit_code": exit_code, "stdout": stdout, "stderr": stderr, "truncated": truncated}).to_string(),
                truncated,
            },
            VerificationOutcome::ExitFailed { exit_code, stdout, stderr, truncated } => {
                fail(json!({"status": "exit_failed", "exit_code": exit_code, "stdout": stdout, "stderr": stderr, "truncated": truncated}).to_string())
            }
            VerificationOutcome::TimedOut { stdout, stderr, truncated } => {
                fail(json!({"status": "timed_out", "stdout": stdout, "stderr": stderr, "truncated": truncated}).to_string())
            }
            VerificationOutcome::Denied { reason } => deny(reason),
            VerificationOutcome::Cancelled { .. } => ToolOutcome::Cancelled,
            VerificationOutcome::Unknown { reason } => fail(format!("unknown: {reason}")),
        }
    }
}

#[async_trait]
impl HostPort for ScopedWorkerHost {
    async fn execute_tool(&self, proposal: ToolProposal, cancel: CancellationToken) -> ToolOutcome {
        if cancel.is_cancelled() {
            return ToolOutcome::Cancelled;
        }
        match proposal.name.as_str() {
            DELEGATE_CREW_TOOL_NAME => deny("nested crew delegation is denied for child workers"),
            "read_file" => self.try_read(&proposal).unwrap_or_else(|e| e),
            "edit_file" => self.try_edit(&proposal, cancel).await.unwrap_or_else(|e| e),
            "run_verification" => self.run_verify(proposal, cancel).await,
            other => deny(format!("tool '{other}' not allowed in crew worker")),
        }
    }
}
