//! Scoped, single-use approval grant types for revision-bound file edits.

use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::receipts::canonical_request_digest;

pub(super) const EDIT_CAPABILITY_VERSION: u32 = 1;

/// Single-use approval scope binding an edit to exact run, step, call, thread,
/// project, canonical checkout, relative path, input file revision, exact patch
/// digest, and expiration timestamp.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditGrantBinding {
    pub run_id: String,
    pub step_index: u32,
    pub call_id: String,
    pub thread_id: String,
    pub project_id: String,
    pub checkout_canonical: PathBuf,
    pub relative_path: String,
    pub expected_input_revision_sha256: String,
    pub exact_patch_digest_sha256: String,
    pub expires_at_unix_secs: u64,
}

impl EditGrantBinding {
    /// Deterministic SHA-256 hex digest covering every field of this binding.
    pub fn binding_digest(&self) -> String {
        let payload = json!({
            "call_id": self.call_id,
            "checkout_canonical": self.checkout_canonical.to_string_lossy(),
            "exact_patch_digest_sha256": self.exact_patch_digest_sha256,
            "expected_input_revision_sha256": self.expected_input_revision_sha256,
            "expires_at_unix_secs": self.expires_at_unix_secs,
            "project_id": self.project_id,
            "relative_path": self.relative_path,
            "run_id": self.run_id,
            "step_index": self.step_index,
            "thread_id": self.thread_id,
        });
        canonical_request_digest(
            "edit_grant_binding",
            &payload,
            EDIT_CAPABILITY_VERSION,
            Some(&self.expected_input_revision_sha256),
        )
    }

    pub fn is_expired(&self, now_unix_secs: u64) -> bool {
        now_unix_secs >= self.expires_at_unix_secs
    }
}

/// Scoped, single-use token returned by [`EditApprovalGate`] upon approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditGrantToken {
    pub grant_id: String,
    pub binding_digest: String,
    pub expires_at_unix_secs: u64,
}

impl EditGrantToken {
    /// Mints a grant token bound to `binding`.
    pub fn for_binding(grant_id: impl Into<String>, binding: &EditGrantBinding) -> Self {
        Self {
            grant_id: grant_id.into(),
            binding_digest: binding.binding_digest(),
            expires_at_unix_secs: binding.expires_at_unix_secs,
        }
    }

    /// Verifies that this token matches `binding` and has not expired.
    pub fn matches_binding(
        &self,
        binding: &EditGrantBinding,
        now_unix_secs: u64,
    ) -> Result<(), &'static str> {
        if self.grant_id.trim().is_empty() {
            return Err("approval grant token has empty grant_id");
        }
        if self.binding_digest != binding.binding_digest() {
            return Err("approval grant token does not match edit binding");
        }
        if self.expires_at_unix_secs != binding.expires_at_unix_secs {
            return Err("approval grant token expiration does not match binding");
        }
        if now_unix_secs >= self.expires_at_unix_secs || binding.is_expired(now_unix_secs) {
            return Err("approval grant token has expired");
        }
        Ok(())
    }
}

/// Decision returned by an [`EditApprovalGate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approved(EditGrantToken),
    Denied(String),
    Expired,
    Cancelled,
}

/// Approval boundary consulted before any `edit_file` mutation is dispatched.
#[async_trait]
pub trait EditApprovalGate: Send + Sync {
    async fn request_approval(
        &self,
        binding: &EditGrantBinding,
        unified_diff: &str,
        cancel: CancellationToken,
    ) -> ApprovalDecision;
}
