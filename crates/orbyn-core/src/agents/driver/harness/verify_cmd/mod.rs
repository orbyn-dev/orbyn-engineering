//! Bounded verification command runner executed through the host.
//!
//! Enforces host confinement capability checks, predeclared non-shell command profiles,
//! per-invocation approval, durable step-receipt intent/dispatch tracking, minimal
//! scrubbed environments, bounded output capture with secret redaction, and owned
//! process-tree termination on timeout or cancellation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::PolicyEffect;
use orbyn_harness::{StepReceiptKey, StepReceiptState};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::receipts::StepReceiptCoordinator;
use crate::store::{AuditRecord, Store};

mod exec;
#[cfg(test)]
mod exec_tests;
mod profile;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use profile::probe_verification_confinement_for_platform;
pub use profile::{
    ApprovedVerificationProfile, HostConfinementCapability, is_shell_executable,
    probe_verification_confinement,
};

const VERIFY_CAPABILITY_VERSION: u32 = 1;

/// Decision returned by [`CommandApprovalGate`] for a single verification invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandApprovalDecision {
    Approved,
    Denied(String),
    Expired,
    Cancelled,
}

/// Per-invocation approval boundary for bounded verification commands.
#[async_trait]
pub trait CommandApprovalGate: Send + Sync {
    async fn approve_command(
        &self,
        run_id: &str,
        profile_id: &str,
        checkout: &Path,
        cancel: CancellationToken,
    ) -> CommandApprovalDecision;
}

/// Exact outcome of a bounded verification command invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerificationOutcome {
    Passed {
        exit_code: i32,
        stdout: String,
        stderr: String,
        truncated: bool,
    },
    ExitFailed {
        exit_code: i32,
        stdout: String,
        stderr: String,
        truncated: bool,
    },
    TimedOut {
        stdout: String,
        stderr: String,
        truncated: bool,
    },
    Denied {
        reason: String,
    },
    Cancelled {
        stdout: String,
        stderr: String,
    },
    Unknown {
        reason: String,
    },
}

struct AuditCtx<'a> {
    run_id: &'a str,
    thread_id: &'a str,
    call_id: &'a str,
    step_index: u32,
    target: &'a str,
}

/// Host-side runner for approved, bounded, non-shell verification commands.
pub struct BoundedVerificationHost {
    store: Arc<Store>,
    receipts: StepReceiptCoordinator,
    confinement: HostConfinementCapability,
    approved_profiles: BTreeMap<String, ApprovedVerificationProfile>,
    gate: Arc<dyn CommandApprovalGate>,
    commands_enabled: bool,
    data_dir: Option<PathBuf>,
}

impl BoundedVerificationHost {
    /// Creates a new verification host with `commands_enabled` defaulting to `false`.
    pub fn new(
        store: Arc<Store>,
        confinement: HostConfinementCapability,
        gate: Arc<dyn CommandApprovalGate>,
    ) -> Self {
        let receipts = StepReceiptCoordinator::new(Arc::clone(&store));
        Self {
            store,
            receipts,
            confinement,
            approved_profiles: BTreeMap::new(),
            gate,
            commands_enabled: false,
            data_dir: None,
        }
    }

    pub fn with_commands_enabled(mut self, enabled: bool) -> Self {
        self.commands_enabled = enabled;
        self
    }

    pub fn with_data_dir(mut self, data_dir: PathBuf) -> Self {
        self.data_dir = Some(data_dir);
        self
    }

    pub fn with_profile(mut self, profile: ApprovedVerificationProfile) -> Self {
        self.approved_profiles
            .insert(profile.profile_id.clone(), profile);
        self
    }

    pub fn with_profiles<I: IntoIterator<Item = ApprovedVerificationProfile>>(
        mut self,
        profiles: I,
    ) -> Self {
        for profile in profiles {
            self.approved_profiles
                .insert(profile.profile_id.clone(), profile);
        }
        self
    }

    /// True only when command execution is explicitly enabled AND host confinement is supported.
    pub fn is_capability_advertised(&self) -> bool {
        self.commands_enabled && self.confinement.is_supported()
    }

    /// Alias for [`Self::is_capability_advertised`].
    pub fn advertise_command_execution(&self) -> bool {
        self.is_capability_advertised()
    }

    fn record_audit(
        &self,
        ctx: &AuditCtx<'_>,
        decision: PolicyEffect,
        reason: Option<&str>,
    ) -> Result<(), String> {
        let mut detail = json!({
            "call_id": ctx.call_id,
            "step_index": ctx.step_index,
            "profile_id": ctx.target,
        });
        if let Some(reason) = reason {
            detail["reason"] = json!(reason);
        }
        let record = AuditRecord {
            actor: "harness".into(),
            action: "harness.verify_command".into(),
            target: ctx.target.to_owned(),
            decision: Some(decision),
            source: "orbyn-harness".into(),
            thread_id: Some(ctx.thread_id.to_owned()),
            run_id: Some(ctx.run_id.to_owned()),
            detail,
        };
        self.store
            .append_audit(&record)
            .map(|_| ())
            .map_err(|_| "failed to record verification audit entry".to_owned())
    }

    fn audit_and_deny(&self, ctx: &AuditCtx<'_>, reason: String) -> VerificationOutcome {
        if let Err(err) = self.record_audit(ctx, PolicyEffect::Deny, Some(&reason)) {
            return VerificationOutcome::Unknown { reason: err };
        }
        VerificationOutcome::Denied { reason }
    }

    async fn check_scope(
        &self,
        run_id: &str,
        thread_id: &str,
        project_id: &str,
        checkout: &Path,
    ) -> Result<PathBuf, String> {
        if !self.commands_enabled {
            return Err("verification command execution is disabled".into());
        }
        if let HostConfinementCapability::Unsupported { reason } = &self.confinement {
            return Err(format!("host confinement unsupported: {reason}"));
        }
        match self.store.run(run_id) {
            Ok(run) if !run.state.is_terminal() && run.thread_id == thread_id => {}
            _ => return Err("run is no longer active".into()),
        }
        let canonical_checkout = match self.store.thread(thread_id) {
            Ok(thread) if thread.project_id == project_id => {
                let checkout_buf = checkout.to_path_buf();
                let thread_cwd = PathBuf::from(thread.cwd);
                tokio::task::spawn_blocking(move || {
                    match (
                        crate::util::canonicalize(&checkout_buf),
                        crate::util::canonicalize(&thread_cwd),
                    ) {
                        (Ok(left), Ok(right)) if left == right => Some(left),
                        _ => None,
                    }
                })
                .await
                .ok()
                .flatten()
            }
            _ => None,
        };
        let Some(canonical_checkout) = canonical_checkout else {
            return Err("checkout does not match thread scope".into());
        };
        match self.store.project(project_id) {
            Ok(project) if project.trusted => Ok(canonical_checkout),
            _ => Err("project is not trusted".into()),
        }
    }

    fn deny_intent_receipt(
        &self,
        key: &StepReceiptKey,
        digest: &str,
        ctx: &AuditCtx<'_>,
        reason: String,
    ) -> VerificationOutcome {
        let _ = self.receipts.record_outcome(
            key,
            digest,
            StepReceiptState::Denied,
            Some(&reason),
            None,
        );
        self.audit_and_deny(ctx, reason)
    }

    /// Runs a single approved verification command under host policy, receipts, and bounds.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_verification(
        &self,
        run_id: &str,
        thread_id: &str,
        project_id: &str,
        checkout: &Path,
        step_index: u32,
        call_id: &str,
        profile_id: &str,
        cancel: CancellationToken,
    ) -> VerificationOutcome {
        if cancel.is_cancelled() {
            return VerificationOutcome::Cancelled {
                stdout: String::new(),
                stderr: String::new(),
            };
        }
        let ctx = AuditCtx {
            run_id,
            thread_id,
            call_id,
            step_index,
            target: profile_id,
        };

        // 1. Check capability, confinement, active run, checkout/project scope, trust, and profile.
        let canonical_checkout = match self
            .check_scope(run_id, thread_id, project_id, checkout)
            .await
        {
            Ok(path) => path,
            Err(reason) => return self.audit_and_deny(&ctx, reason),
        };
        let Some(profile) = self.approved_profiles.get(profile_id).cloned() else {
            return self.audit_and_deny(
                &ctx,
                format!("unapproved verification profile: {profile_id}"),
            );
        };
        if let Err(reason) = profile.validate() {
            return self.audit_and_deny(&ctx, reason);
        }

        // 2. Persist StepReceiptIntent BEFORE approval/dispatch.
        let key = StepReceiptKey {
            run_id: run_id.to_owned(),
            step_index,
            call_id: call_id.to_owned(),
        };
        let args_json = json!({
            "profile_id": profile.profile_id,
            "executable": profile.executable,
            "args": profile.args,
        });
        let receipt = match self.receipts.persist_intent(
            key.clone(),
            "verify_command",
            &args_json,
            VERIFY_CAPABILITY_VERSION,
            None,
        ) {
            Ok(record) => record,
            Err(err) => return self.audit_and_deny(&ctx, format!("step receipt conflict: {err}")),
        };

        match receipt.state {
            StepReceiptState::Dispatched | StepReceiptState::Unknown => {
                let reason =
                    "verification step was interrupted in flight and will not be re-run automatically"
                        .to_owned();
                let _ = self.record_audit(&ctx, PolicyEffect::Deny, Some(&reason));
                return VerificationOutcome::Unknown { reason };
            }
            StepReceiptState::Completed | StepReceiptState::Failed | StepReceiptState::Denied => {
                return self.audit_and_deny(
                    &ctx,
                    format!("verification step already finalized ({:?})", receipt.state),
                );
            }
            StepReceiptState::Intent => {}
        }

        // 3. Request per-invocation approval via CommandApprovalGate using canonical checkout.
        let decision = self
            .gate
            .approve_command(run_id, profile_id, &canonical_checkout, cancel.clone())
            .await;
        match decision {
            CommandApprovalDecision::Approved => {}
            CommandApprovalDecision::Denied(reason) => {
                return self.deny_intent_receipt(&key, &receipt.request_digest, &ctx, reason);
            }
            CommandApprovalDecision::Expired => {
                return self.deny_intent_receipt(
                    &key,
                    &receipt.request_digest,
                    &ctx,
                    "command approval expired".into(),
                );
            }
            CommandApprovalDecision::Cancelled => {
                let reason = "command approval cancelled".to_owned();
                let _ = self.receipts.record_outcome(
                    &key,
                    &receipt.request_digest,
                    StepReceiptState::Denied,
                    Some(&reason),
                    None,
                );
                let _ = self.record_audit(&ctx, PolicyEffect::Deny, Some(&reason));
                return VerificationOutcome::Cancelled {
                    stdout: String::new(),
                    stderr: String::new(),
                };
            }
        }

        // 3b. Re-verify cancellation and active scope after approval before dispatch.
        if cancel.is_cancelled() {
            let reason = "verification cancelled before dispatch".to_owned();
            let _ = self.receipts.record_outcome(
                &key,
                &receipt.request_digest,
                StepReceiptState::Denied,
                Some(&reason),
                None,
            );
            let _ = self.record_audit(&ctx, PolicyEffect::Deny, Some(&reason));
            return VerificationOutcome::Cancelled {
                stdout: String::new(),
                stderr: String::new(),
            };
        }
        let canonical_checkout = match self
            .check_scope(run_id, thread_id, project_id, &canonical_checkout)
            .await
        {
            Ok(path) => path,
            Err(reason) => {
                return self.deny_intent_receipt(&key, &receipt.request_digest, &ctx, reason);
            }
        };

        // 4. Mark receipt Dispatched BEFORE spawn and record append-only audit entry.
        if let Err(err) = self.receipts.mark_dispatched(&key, &receipt.request_digest) {
            return VerificationOutcome::Unknown {
                reason: format!("failed to mark verification step dispatched: {err}"),
            };
        }
        if let Err(reason) = self.record_audit(&ctx, PolicyEffect::Allow, None) {
            return VerificationOutcome::Unknown { reason };
        }

        // 5 & 6. Confine, spawn via ManagedChild, bound pipes, and race timeout/cancellation.
        let outcome = exec::execute_bounded_process(
            &profile,
            &canonical_checkout,
            self.data_dir.as_deref(),
            cancel,
        )
        .await;

        // 7. Finalize durable step receipt with redacted summary.
        let (final_state, summary) = outcome_receipt_summary(&outcome);
        let _ = self.receipts.record_outcome(
            &key,
            &receipt.request_digest,
            final_state,
            Some(&summary),
            None,
        );
        outcome
    }
}

fn outcome_receipt_summary(outcome: &VerificationOutcome) -> (StepReceiptState, String) {
    match outcome {
        VerificationOutcome::Passed {
            exit_code,
            stdout,
            stderr,
            ..
        } => (
            StepReceiptState::Completed,
            format!("exit={exit_code}\nstdout:\n{stdout}\nstderr:\n{stderr}"),
        ),
        VerificationOutcome::ExitFailed {
            exit_code,
            stdout,
            stderr,
            ..
        } => (
            StepReceiptState::Failed,
            format!("exit={exit_code}\nstdout:\n{stdout}\nstderr:\n{stderr}"),
        ),
        VerificationOutcome::TimedOut { stdout, stderr, .. } => (
            StepReceiptState::Failed,
            format!("timed_out\nstdout:\n{stdout}\nstderr:\n{stderr}"),
        ),
        VerificationOutcome::Cancelled { stdout, stderr } => (
            StepReceiptState::Failed,
            format!("cancelled\nstdout:\n{stdout}\nstderr:\n{stderr}"),
        ),
        VerificationOutcome::Denied { reason } => (StepReceiptState::Denied, reason.clone()),
        VerificationOutcome::Unknown { reason } => (StepReceiptState::Unknown, reason.clone()),
    }
}
