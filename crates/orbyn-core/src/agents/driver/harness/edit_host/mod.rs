//! Revision-bound, approval-gated `HostPort` for applying a single verified file edit.

#[cfg(test)]
mod edge_tests;
mod grant;
mod patch;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use orbyn_contracts::PolicyEffect;
use orbyn_harness::{HostPort, StepReceiptKey, StepReceiptState, ToolOutcome, ToolProposal};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::host_port::{DEFAULT_HARNESS_MAX_READ_BYTES, ReadOnlyHostPort};
use crate::agents::driver::harness::receipts::{StepReceiptCoordinator, canonical_request_digest};
use crate::store::{AuditRecord, Snapshot, Store};

use grant::EDIT_CAPABILITY_VERSION;
pub use grant::{ApprovalDecision, EditApprovalGate, EditGrantBinding, EditGrantToken};
pub use patch::{EditError, revert_approved_edit, sha256_hex};
use patch::{apply_verified_edit, parse_edit_file_args, validate_and_prepare_edit};

const DEFAULT_APPROVAL_TTL_SECS: u64 = 300;
const MAX_DIFF_PREVIEW_BYTES: usize = 2048;
const MAX_TRACKED_FILES: i64 = 200;
const MAX_RUN_TRACKED_BYTES: i64 = 32 * 1024 * 1024;
const MAX_TOTAL_TRACKED_BYTES: i64 = 512 * 1024 * 1024;

type ClockFn = Arc<dyn Fn() -> u64 + Send + Sync>;

fn system_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn bound_diff_preview(diff: &str, max_bytes: usize) -> (String, bool) {
    if diff.len() <= max_bytes {
        return (diff.to_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !diff.is_char_boundary(end) {
        end -= 1;
    }
    (diff[..end].to_owned(), true)
}

struct InFlightGuard<'a> {
    set: &'a Mutex<HashSet<(u32, String)>>,
    key: (u32, String),
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.key);
        }
    }
}

struct ReceiptCtx<'a> {
    proposal: &'a ToolProposal,
    key: &'a StepReceiptKey,
    digest: &'a str,
    target: &'a str,
}

/// Governed, run-scoped `HostPort` that delegates reads to [`ReadOnlyHostPort`]
/// and gates `edit_file` behind explicit opt-in (`edit_enabled`), durable step
/// receipts, revision checks, and a scoped single-use [`EditApprovalGate`].
pub struct ApprovedEditHostPort {
    read_only: ReadOnlyHostPort,
    store: Arc<Store>,
    receipts: StepReceiptCoordinator,
    approval_gate: Arc<dyn EditApprovalGate>,
    project_id: String,
    run_id: String,
    thread_id: String,
    checkout: PathBuf,
    edit_enabled: bool,
    max_edit_bytes: usize,
    step_index: u32,
    approval_ttl_secs: u64,
    clock: ClockFn,
    consumed_grants: Mutex<HashSet<String>>,
    in_flight: Mutex<HashSet<(u32, String)>>,
}

impl ApprovedEditHostPort {
    /// Creates a new host port with `edit_enabled` defaulting to `false` (fail-closed).
    pub fn new(
        store: Arc<Store>,
        project_id: String,
        run_id: String,
        thread_id: String,
        checkout: PathBuf,
        approval_gate: Arc<dyn EditApprovalGate>,
    ) -> Self {
        let read_only = ReadOnlyHostPort::new(
            Arc::clone(&store),
            project_id.clone(),
            run_id.clone(),
            thread_id.clone(),
            checkout.clone(),
        );
        let receipts = StepReceiptCoordinator::new(Arc::clone(&store));
        Self {
            read_only,
            store,
            receipts,
            approval_gate,
            project_id,
            run_id,
            thread_id,
            checkout,
            edit_enabled: false,
            max_edit_bytes: DEFAULT_HARNESS_MAX_READ_BYTES,
            step_index: 0,
            approval_ttl_secs: DEFAULT_APPROVAL_TTL_SECS,
            clock: Arc::new(system_unix_secs),
            consumed_grants: Mutex::new(HashSet::new()),
            in_flight: Mutex::new(HashSet::new()),
        }
    }

    pub fn with_edit_enabled(mut self, enabled: bool) -> Self {
        self.edit_enabled = enabled;
        self
    }

    pub fn with_max_edit_bytes(mut self, max_edit_bytes: usize) -> Self {
        self.max_edit_bytes = max_edit_bytes;
        self.read_only = self.read_only.with_max_read_bytes(max_edit_bytes);
        self
    }

    pub fn with_step_index(mut self, step_index: u32) -> Self {
        self.step_index = step_index;
        self
    }

    pub fn with_approval_ttl_secs(mut self, ttl_secs: u64) -> Self {
        self.approval_ttl_secs = ttl_secs;
        self
    }

    pub fn with_clock(mut self, clock: ClockFn) -> Self {
        self.clock = clock;
        self
    }

    fn record_audit(
        &self,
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
        if let Err(err) = self.record_audit(
            proposal,
            target,
            PolicyEffect::Deny,
            json!({ "reason": reason }),
        ) {
            return err;
        }
        ToolOutcome::Denied { reason }
    }

    fn finalize_non_allow(
        &self,
        ctx: &ReceiptCtx<'_>,
        state: StepReceiptState,
        reason: String,
        outcome: ToolOutcome,
    ) -> ToolOutcome {
        let receipt_res =
            self.receipts
                .record_outcome(ctx.key, ctx.digest, state, Some(&reason), None);
        if let Err(err) = self.record_audit(
            ctx.proposal,
            ctx.target,
            PolicyEffect::Deny,
            json!({ "reason": reason }),
        ) {
            return err;
        }
        if receipt_res.is_err() {
            return ToolOutcome::Failed {
                reason: "failed to finalize edit step receipt".into(),
            };
        }
        outcome
    }

    fn finalize_deny(&self, ctx: &ReceiptCtx<'_>, reason: String) -> ToolOutcome {
        self.finalize_non_allow(
            ctx,
            StepReceiptState::Denied,
            reason.clone(),
            ToolOutcome::Denied { reason },
        )
    }

    fn finalize_fail(&self, ctx: &ReceiptCtx<'_>, reason: String) -> ToolOutcome {
        self.finalize_non_allow(
            ctx,
            StepReceiptState::Failed,
            reason.clone(),
            ToolOutcome::Failed { reason },
        )
    }

    fn finalize_cancel(&self, ctx: &ReceiptCtx<'_>, reason: &str) -> ToolOutcome {
        self.finalize_non_allow(
            ctx,
            StepReceiptState::Denied,
            reason.to_owned(),
            ToolOutcome::Cancelled,
        )
    }

    fn acquire_in_flight(&self, call_id: &str) -> Result<InFlightGuard<'_>, String> {
        let key = (self.step_index, call_id.to_owned());
        let mut guard = self
            .in_flight
            .lock()
            .map_err(|_| "in-flight edit lock poisoned".to_owned())?;
        if !guard.insert(key.clone()) {
            return Err("edit for this call_id is already in progress".to_owned());
        }
        Ok(InFlightGuard {
            set: &self.in_flight,
            key,
        })
    }

    fn claim_single_use_grant(&self, grant_id: &str) -> Result<(), String> {
        let mut guard = self
            .consumed_grants
            .lock()
            .map_err(|_| "approval grant lock poisoned".to_owned())?;
        if !guard.insert(grant_id.to_owned()) {
            return Err("approval grant token has already been used".to_owned());
        }
        Ok(())
    }

    fn map_io_outcome<T>(
        &self,
        ctx: &ReceiptCtx<'_>,
        res: Result<Result<T, EditError>, tokio::task::JoinError>,
        join_err: &str,
    ) -> Result<T, ToolOutcome> {
        match res {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(EditError::Denied(reason))) => Err(self.finalize_deny(ctx, reason)),
            Ok(Err(EditError::Failed(reason))) => Err(self.finalize_fail(ctx, reason)),
            Err(_) => Err(self.finalize_fail(ctx, join_err.to_owned())),
        }
    }

    fn record_changed_file_snapshots(&self, relative_path: &str, before: Vec<u8>, after: Vec<u8>) {
        let limits = (MAX_TRACKED_FILES, MAX_RUN_TRACKED_BYTES);
        for (bytes, done) in [(before, false), (after, true)] {
            let _ = self.store.record_change(
                &self.run_id,
                relative_path,
                Snapshot::Stored(bytes),
                done,
                limits,
            );
        }
        let _ = self.store.prune_changes(MAX_TOTAL_TRACKED_BYTES);
    }

    async fn execute_edit_file(
        &self,
        proposal: &ToolProposal,
        cancel: CancellationToken,
    ) -> ToolOutcome {
        let target_hint = proposal
            .arguments
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&proposal.name)
            .to_owned();

        if let Err(reason) = self.read_only.verify_run_scope().await {
            return self.audit_and_deny(proposal, &target_hint, reason);
        }

        let args = match parse_edit_file_args(&proposal.arguments) {
            Ok(args) => args,
            Err(reason) => return self.audit_and_deny(proposal, &target_hint, reason),
        };

        let _in_flight_guard = match self.acquire_in_flight(&proposal.call_id) {
            Ok(guard) => guard,
            Err(reason) => return ToolOutcome::Failed { reason },
        };

        let receipt_key = StepReceiptKey {
            run_id: self.run_id.clone(),
            step_index: self.step_index,
            call_id: proposal.call_id.clone(),
        };
        let request_digest = canonical_request_digest(
            &proposal.name,
            &proposal.arguments,
            EDIT_CAPABILITY_VERSION,
            Some(&args.expected_revision),
        );

        let receipt = match self.receipts.persist_intent(
            receipt_key.clone(),
            &proposal.name,
            &proposal.arguments,
            EDIT_CAPABILITY_VERSION,
            Some(args.expected_revision.clone()),
        ) {
            Ok(record) => record,
            Err(_) => {
                let reason = "step receipt conflict for duplicate call_id".to_owned();
                let _ = self.record_audit(
                    proposal,
                    &args.path,
                    PolicyEffect::Deny,
                    json!({ "reason": reason }),
                );
                return ToolOutcome::Failed { reason };
            }
        };

        if let Some(outcome) = outcome_for_existing_receipt(receipt) {
            return outcome;
        }

        let initial_ctx = ReceiptCtx {
            proposal,
            key: &receipt_key,
            digest: &request_digest,
            target: &args.path,
        };

        let checkout = self.checkout.clone();
        let args_for_prepare = args.clone();
        let max_bytes = self.max_edit_bytes;
        let prep_res = tokio::task::spawn_blocking(move || {
            validate_and_prepare_edit(&checkout, &args_for_prepare, max_bytes)
        })
        .await;
        let prepared =
            match self.map_io_outcome(&initial_ctx, prep_res, "file inspection task failed") {
                Ok(p) => p,
                Err(outcome) => return outcome,
            };

        let ctx = ReceiptCtx {
            proposal,
            key: &receipt_key,
            digest: &request_digest,
            target: &prepared.relative_path,
        };

        let issued_at = (self.clock)();
        let binding = EditGrantBinding {
            run_id: self.run_id.clone(),
            step_index: self.step_index,
            call_id: proposal.call_id.clone(),
            thread_id: self.thread_id.clone(),
            project_id: self.project_id.clone(),
            checkout_canonical: prepared.checkout_canonical.clone(),
            relative_path: prepared.relative_path.clone(),
            expected_input_revision_sha256: prepared.previous_revision.clone(),
            exact_patch_digest_sha256: prepared.exact_patch_digest_sha256.clone(),
            expires_at_unix_secs: issued_at.saturating_add(self.approval_ttl_secs),
        };

        let decision = self
            .approval_gate
            .request_approval(&binding, &prepared.unified_diff, cancel.clone())
            .await;

        if cancel.is_cancelled() {
            return self.finalize_cancel(&ctx, "edit cancelled");
        }

        let grant = match decision {
            ApprovalDecision::Approved(token) => {
                let now = (self.clock)();
                if let Err(reason) = token.matches_binding(&binding, now) {
                    return self.finalize_deny(&ctx, reason.to_owned());
                }
                if let Err(reason) = self.claim_single_use_grant(&token.grant_id) {
                    return self.finalize_deny(&ctx, reason);
                }
                token
            }
            ApprovalDecision::Denied(reason) => return self.finalize_deny(&ctx, reason),
            ApprovalDecision::Expired => {
                return self.finalize_deny(&ctx, "approval request expired".into());
            }
            ApprovalDecision::Cancelled => return self.finalize_cancel(&ctx, "approval cancelled"),
        };

        if let Err(reason) = self.read_only.verify_run_scope().await {
            return self.finalize_deny(&ctx, reason);
        }

        if cancel.is_cancelled() {
            return self.finalize_cancel(&ctx, "edit cancelled");
        }

        if self
            .receipts
            .mark_dispatched(&receipt_key, &request_digest)
            .is_err()
        {
            return self.finalize_fail(
                &ctx,
                "failed to mark edit step receipt as dispatched".into(),
            );
        }

        let checkout = self.checkout.clone();
        let expected_checkout = binding.checkout_canonical.clone();
        let rel_for_apply = prepared.relative_path.clone();
        let expected_rev = prepared.previous_revision.clone();
        let updated_bytes = prepared.updated_bytes.clone();
        let write_res = tokio::task::spawn_blocking(move || {
            apply_verified_edit(
                &checkout,
                &expected_checkout,
                &rel_for_apply,
                &expected_rev,
                &updated_bytes,
                max_bytes,
            )
        })
        .await;
        let resulting_revision =
            match self.map_io_outcome(&ctx, write_res, "file write task failed") {
                Ok(rev) => rev,
                Err(outcome) => return outcome,
            };

        self.record_changed_file_snapshots(
            &prepared.relative_path,
            prepared.original_bytes,
            prepared.updated_bytes,
        );

        let (diff_preview, diff_truncated) =
            bound_diff_preview(&prepared.unified_diff, MAX_DIFF_PREVIEW_BYTES);
        let result_json = json!({
            "path": prepared.relative_path,
            "previous_revision": prepared.previous_revision,
            "resulting_revision": resulting_revision,
            "diff": diff_preview,
            "diff_truncated": diff_truncated,
        })
        .to_string();

        if let Err(err) = self.record_audit(
            proposal,
            &prepared.relative_path,
            PolicyEffect::Allow,
            json!({
                "grant_id": grant.grant_id,
                "previous_revision": prepared.previous_revision,
                "resulting_revision": resulting_revision,
                "patch_digest": prepared.exact_patch_digest_sha256,
            }),
        ) {
            let reason = match &err {
                ToolOutcome::Failed { reason } => reason.as_str(),
                _ => "failed to record tool audit entry",
            };
            let _ = self.receipts.record_outcome(
                &receipt_key,
                &request_digest,
                StepReceiptState::Failed,
                Some(reason),
                Some(&resulting_revision),
            );
            return err;
        }

        if self
            .receipts
            .record_outcome(
                &receipt_key,
                &request_digest,
                StepReceiptState::Completed,
                Some(&result_json),
                Some(&resulting_revision),
            )
            .is_err()
        {
            return ToolOutcome::Failed {
                reason: "failed to finalize edit step receipt".into(),
            };
        }

        ToolOutcome::Completed {
            content: result_json,
            truncated: diff_truncated,
        }
    }
}

fn outcome_for_existing_receipt(receipt: orbyn_harness::StepReceiptRecord) -> Option<ToolOutcome> {
    match receipt.state {
        StepReceiptState::Intent => None,
        StepReceiptState::Completed => {
            let content = receipt.redacted_result.unwrap_or_default();
            let truncated = serde_json::from_str::<serde_json::Value>(&content)
                .ok()
                .and_then(|v| v.get("diff_truncated").and_then(serde_json::Value::as_bool))
                .unwrap_or(false);
            Some(ToolOutcome::Completed { content, truncated })
        }
        StepReceiptState::Dispatched | StepReceiptState::Unknown => Some(ToolOutcome::Failed {
            reason: "unconfirmed prior edit requires reconciliation".into(),
        }),
        StepReceiptState::Denied => Some(ToolOutcome::Denied {
            reason: receipt
                .redacted_result
                .unwrap_or_else(|| "prior edit was denied".into()),
        }),
        StepReceiptState::Failed => Some(ToolOutcome::Failed {
            reason: receipt
                .redacted_result
                .unwrap_or_else(|| "prior edit failed".into()),
        }),
    }
}

#[async_trait]
impl HostPort for ApprovedEditHostPort {
    async fn execute_tool(&self, proposal: ToolProposal, cancel: CancellationToken) -> ToolOutcome {
        if cancel.is_cancelled() {
            return ToolOutcome::Cancelled;
        }

        if proposal.name == "edit_file" && self.edit_enabled {
            return self.execute_edit_file(&proposal, cancel).await;
        }

        self.read_only.execute_tool(proposal, cancel).await
    }
}
