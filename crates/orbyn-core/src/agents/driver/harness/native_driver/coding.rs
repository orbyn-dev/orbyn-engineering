//! Governed coding mode policy, approval bridges, crash-recovery receipt
//! reconciliation, and composite `HostPort` for [`super::OrbynHarnessDriver`].

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{ActionKind, PermissionMode};
use orbyn_harness::{HostPort, StepReceiptState, ToolDefinition, ToolOutcome, ToolProposal};
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::read_file_tool_definition;
use crate::agents::driver::harness::edit_host::{
    ApprovalDecision, ApprovedEditHostPort, EditApprovalGate, EditGrantBinding, EditGrantToken,
    sha256_hex,
};
use crate::agents::driver::harness::receipts::{StepReceiptCoordinator, canonical_request_digest};
use crate::agents::driver::harness::verify_cmd::{
    ApprovedVerificationProfile, BoundedVerificationHost, CommandApprovalDecision,
    CommandApprovalGate, HostConfinementCapability, VerificationOutcome,
};
use crate::agents::driver::{EngineEvent, PermissionRequest, RunKind, RunSpec};
use crate::governance::approvals::Verdict;
use crate::store::Store;
use crate::util::new_id;

const EDIT_CAPABILITY_VERSION: u32 = 1;
const VERIFY_CAPABILITY_VERSION: u32 = 1;

/// Returns the tool definition for revision-bound, approval-gated `edit_file`.
pub fn edit_file_tool_definition() -> ToolDefinition {
    ToolDefinition {
        name: "edit_file".into(),
        description: "Apply a single-hunk UTF-8 text edit inside the project checkout. Requires \
                      the exact SHA-256 `expected_revision` returned by `read_file` and user approval."
            .into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative path to the file inside the project checkout."
                },
                "expected_revision": {
                    "type": "string",
                    "description": "64-character lowercase SHA-256 hex digest of the current file bytes."
                },
                "old_text": {
                    "type": "string",
                    "description": "Exact existing text snippet to replace (must match uniquely)."
                },
                "new_text": {
                    "type": "string",
                    "description": "Replacement text."
                }
            },
            "required": ["path", "expected_revision", "old_text", "new_text"],
            "additionalProperties": false
        }),
    }
}

/// Returns the tool definition for predeclared, confined, approval-gated `run_verification`.
pub fn run_verification_tool_definition(
    profiles: &[ApprovedVerificationProfile],
) -> ToolDefinition {
    let profile_ids: Vec<&str> = profiles.iter().map(|p| p.profile_id.as_str()).collect();
    ToolDefinition {
        name: "run_verification".into(),
        description: "Run one predeclared, confined, non-shell verification command profile \
                      inside the project checkout after user approval."
            .into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "profile_id": {
                    "type": "string",
                    "enum": profile_ids,
                    "description": "Identifier of the predeclared verification profile to execute."
                }
            },
            "required": ["profile_id"],
            "additionalProperties": false
        }),
    }
}

/// Effective coding-mode capabilities evaluated once at run admission and
/// enforced identically at tool advertisement and tool dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CodingModePolicy {
    pub edit_enabled: bool,
    pub verify_enabled: bool,
    pub confinement: HostConfinementCapability,
}

impl CodingModePolicy {
    pub(crate) fn evaluate(
        driver_coding_enabled: bool,
        spec: &RunSpec,
        profiles: &[ApprovedVerificationProfile],
        confinement: HostConfinementCapability,
    ) -> Self {
        let explicit_read_only = spec
            .options
            .get("read_only")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            || spec
                .options
                .get("harness_mode")
                .is_some_and(|v| v.eq_ignore_ascii_case("read_only"));

        let coding_allowed = driver_coding_enabled
            && spec.kind == RunKind::Turn
            && spec.mode != PermissionMode::NoApprovals
            && !explicit_read_only;

        let valid_profiles = profiles.iter().any(|p| p.validate().is_ok());
        Self {
            edit_enabled: coding_allowed,
            verify_enabled: coding_allowed && confinement.is_supported() && valid_profiles,
            confinement,
        }
    }

    pub(crate) fn is_coding_active(&self) -> bool {
        self.edit_enabled || self.verify_enabled
    }

    /// Computes the exact list of tools advertised to the model for this run.
    /// Returns an empty list whenever the admitted provider does not permit tools.
    pub(crate) fn advertised_tools(
        &self,
        tools_permitted: bool,
        profiles: &[ApprovedVerificationProfile],
    ) -> Vec<ToolDefinition> {
        if !tools_permitted {
            return Vec::new();
        }
        let mut tools = vec![read_file_tool_definition()];
        if self.edit_enabled {
            tools.push(edit_file_tool_definition());
        }
        if self.verify_enabled {
            let valid: Vec<ApprovedVerificationProfile> = profiles
                .iter()
                .filter(|p| p.validate().is_ok())
                .cloned()
                .collect();
            if !valid.is_empty() {
                tools.push(run_verification_tool_definition(&valid));
            }
        }
        tools
    }
}

async fn request_permission_verdict(
    events: &mpsc::Sender<EngineEvent>,
    kind: ActionKind,
    target: String,
    summary: String,
    detail: serde_json::Value,
    paths: Vec<String>,
    cancel: CancellationToken,
) -> Option<Verdict> {
    if cancel.is_cancelled() {
        return None;
    }
    let (reply, verdict_rx) = oneshot::channel();
    let request = PermissionRequest {
        kind,
        target,
        summary,
        detail,
        paths,
        reply,
        cancel: Some(cancel.clone()),
    };
    let send_ok = tokio::select! {
        biased;
        _ = cancel.cancelled() => return None,
        res = events.send(EngineEvent::Permission(request)) => res.is_ok(),
    };
    if !send_ok {
        return Some(Verdict::Deny("The run has ended.".into()));
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        res = verdict_rx => Some(res.unwrap_or_else(|_| Verdict::Deny("The run has ended.".into()))),
    }
}

/// Bridges `EditApprovalGate` to Orbyn's `EngineEvent::Permission` (`ApprovalGate`).
pub(crate) struct DriverEditApprovalGate {
    events: mpsc::Sender<EngineEvent>,
}

impl DriverEditApprovalGate {
    pub(crate) fn new(events: mpsc::Sender<EngineEvent>) -> Self {
        Self { events }
    }
}

#[async_trait]
impl EditApprovalGate for DriverEditApprovalGate {
    async fn request_approval(
        &self,
        binding: &EditGrantBinding,
        unified_diff: &str,
        cancel: CancellationToken,
    ) -> ApprovalDecision {
        let detail = json!({
            "tool": "edit_file",
            "path": binding.relative_path,
            "checkout": binding.checkout_canonical.to_string_lossy(),
            "expected_revision": binding.expected_input_revision_sha256,
            "patch_digest": binding.exact_patch_digest_sha256,
            "binding_digest": binding.binding_digest(),
            "diff": unified_diff,
        });
        match request_permission_verdict(
            &self.events,
            ActionKind::FileChange,
            binding.relative_path.clone(),
            format!("Edit {}", binding.relative_path),
            detail,
            vec![binding.relative_path.clone()],
            cancel,
        )
        .await
        {
            None => ApprovalDecision::Cancelled,
            Some(Verdict::Allow | Verdict::AllowWith(_)) => {
                ApprovalDecision::Approved(EditGrantToken::for_binding(new_id(), binding))
            }
            Some(Verdict::Deny(reason)) => ApprovalDecision::Denied(reason),
        }
    }
}

/// Bridges `CommandApprovalGate` to Orbyn's `EngineEvent::Permission` (`ApprovalGate`).
pub(crate) struct DriverCommandApprovalGate {
    events: mpsc::Sender<EngineEvent>,
    profiles: BTreeMap<String, ApprovedVerificationProfile>,
}

impl DriverCommandApprovalGate {
    pub(crate) fn new(
        events: mpsc::Sender<EngineEvent>,
        profiles: &[ApprovedVerificationProfile],
    ) -> Self {
        Self {
            events,
            profiles: profiles
                .iter()
                .map(|p| (p.profile_id.clone(), p.clone()))
                .collect(),
        }
    }
}

#[async_trait]
impl CommandApprovalGate for DriverCommandApprovalGate {
    async fn approve_command(
        &self,
        run_id: &str,
        profile_id: &str,
        checkout: &Path,
        cancel: CancellationToken,
    ) -> CommandApprovalDecision {
        let (executable, args) = self
            .profiles
            .get(profile_id)
            .map(|p| (p.executable.as_str(), p.args.as_slice()))
            .unwrap_or(("", &[]));
        let detail = json!({
            "tool": "run_verification",
            "run_id": run_id,
            "profile_id": profile_id,
            "checkout": checkout.to_string_lossy(),
            "executable": executable,
            "args": args,
        });
        match request_permission_verdict(
            &self.events,
            ActionKind::Command,
            profile_id.to_owned(),
            format!("Run verification '{profile_id}'"),
            detail,
            Vec::new(),
            cancel,
        )
        .await
        {
            None => CommandApprovalDecision::Cancelled,
            Some(Verdict::Allow | Verdict::AllowWith(_)) => CommandApprovalDecision::Approved,
            Some(Verdict::Deny(reason)) => CommandApprovalDecision::Denied(reason),
        }
    }
}

/// Summary of `Unknown` step receipts reconciled from the immediately preceding
/// interrupted run on the same thread.
#[derive(Clone, Debug, Default)]
pub(crate) struct PriorReconciliation {
    pub unknown_call_ids: HashSet<String>,
    pub unknown_digests: HashSet<String>,
    pub context_notice: Option<String>,
}

/// Reconciles any lingering `Dispatched` receipts on the previous run of `thread_id`
/// (`Dispatched -> Unknown`) and returns the `Unknown` receipts so the resumed turn
/// surfaces them to the model and refuses automatic replay.
pub(crate) fn reconcile_prior_run(
    store: &Arc<Store>,
    thread_id: &str,
    current_run_id: &str,
) -> crate::error::Result<PriorReconciliation> {
    let Some(prev_run_id) = store.previous_run(thread_id, current_run_id)? else {
        return Ok(PriorReconciliation::default());
    };
    let coordinator = StepReceiptCoordinator::new(Arc::clone(store));
    coordinator.reconcile_run(&prev_run_id)?;
    let receipts = coordinator.list_receipts(&prev_run_id)?;

    let mut unknown_call_ids = HashSet::new();
    let mut unknown_digests = HashSet::new();
    let mut summaries = Vec::new();
    for receipt in receipts {
        if receipt.state == StepReceiptState::Unknown {
            unknown_call_ids.insert(receipt.key.call_id.clone());
            unknown_digests.insert(receipt.request_digest.clone());
            summaries.push(format!(
                "tool={} call_id={} state=unknown",
                receipt.tool_name, receipt.key.call_id
            ));
        }
    }
    if summaries.is_empty() {
        return Ok(PriorReconciliation::default());
    }
    let notice = format!(
        "[harness:reconciliation] Prior run {prev_run_id} was interrupted between dispatch and \
         result. Unconfirmed steps (state=Unknown): {}. Do not replay these mutations or \
         verification commands automatically; inspect current repository state first.",
        summaries.join("; ")
    );
    Ok(PriorReconciliation {
        unknown_call_ids,
        unknown_digests,
        context_notice: Some(notice),
    })
}

/// Composite governed `HostPort` for native coding turns:
/// - `read_file` returns checkout-scoped UTF-8 content plus its SHA-256 `revision`
/// - `edit_file` routes through [`ApprovedEditHostPort`] (receipts, revision check, scoped approval)
/// - `run_verification` routes through [`BoundedVerificationHost`] (receipts, confinement, predeclared profiles, approval)
/// - Enforces the same [`CodingModePolicy`] at dispatch as at tool advertisement and
///   refuses automatic replay of `Unknown` receipts from an interrupted prior run.
pub(crate) struct CodingHostPort {
    edit_host: ApprovedEditHostPort,
    verify_host: BoundedVerificationHost,
    profiles: BTreeMap<String, ApprovedVerificationProfile>,
    policy: CodingModePolicy,
    prior: PriorReconciliation,
    project_id: String,
    run_id: String,
    thread_id: String,
    checkout: PathBuf,
}

impl CodingHostPort {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        store: Arc<Store>,
        project_id: String,
        run_id: String,
        thread_id: String,
        checkout: PathBuf,
        policy: CodingModePolicy,
        profiles: Vec<ApprovedVerificationProfile>,
        data_dir: Option<PathBuf>,
        events: mpsc::Sender<EngineEvent>,
        prior: PriorReconciliation,
    ) -> Self {
        let edit_gate: Arc<dyn EditApprovalGate> =
            Arc::new(DriverEditApprovalGate::new(events.clone()));
        let edit_host = ApprovedEditHostPort::new(
            Arc::clone(&store),
            project_id.clone(),
            run_id.clone(),
            thread_id.clone(),
            checkout.clone(),
            edit_gate,
        )
        .with_data_dir(data_dir.clone())
        .with_edit_enabled(policy.edit_enabled);

        let cmd_gate: Arc<dyn CommandApprovalGate> =
            Arc::new(DriverCommandApprovalGate::new(events, &profiles));
        let mut verify_host =
            BoundedVerificationHost::new(store, policy.confinement.clone(), cmd_gate)
                .with_commands_enabled(policy.verify_enabled)
                .with_profiles(profiles.iter().cloned());
        if let Some(dir) = data_dir {
            verify_host = verify_host.with_data_dir(dir);
        }

        let profile_map = profiles
            .into_iter()
            .map(|p| (p.profile_id.clone(), p))
            .collect();

        Self {
            edit_host,
            verify_host,
            profiles: profile_map,
            policy,
            prior,
            project_id,
            run_id,
            thread_id,
            checkout,
        }
    }

    async fn execute_read_with_revision(
        &self,
        proposal: ToolProposal,
        cancel: CancellationToken,
    ) -> ToolOutcome {
        let path = proposal
            .arguments
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_owned();
        match self.edit_host.execute_tool(proposal, cancel).await {
            ToolOutcome::Completed { content, truncated } => {
                let revision = sha256_hex(content.as_bytes());
                ToolOutcome::Completed {
                    content: json!({
                        "path": path,
                        "revision": revision,
                        "content": content,
                    })
                    .to_string(),
                    truncated,
                }
            }
            other => other,
        }
    }

    fn is_blocked_by_prior_unknown_edit(&self, proposal: &ToolProposal) -> bool {
        if self.prior.unknown_call_ids.contains(&proposal.call_id) {
            return true;
        }
        let target_rev = proposal
            .arguments
            .get("expected_revision")
            .and_then(serde_json::Value::as_str);
        let digest = canonical_request_digest(
            &proposal.name,
            &proposal.arguments,
            EDIT_CAPABILITY_VERSION,
            target_rev,
        );
        self.prior.unknown_digests.contains(&digest)
    }

    fn is_blocked_by_prior_unknown_verify(&self, call_id: &str, profile_id: &str) -> bool {
        if self.prior.unknown_call_ids.contains(call_id) {
            return true;
        }
        if let Some(profile) = self.profiles.get(profile_id) {
            let args_json = json!({
                "profile_id": profile.profile_id,
                "executable": profile.executable,
                "args": profile.args,
            });
            let digest = canonical_request_digest(
                "verify_command",
                &args_json,
                VERIFY_CAPABILITY_VERSION,
                None,
            );
            return self.prior.unknown_digests.contains(&digest);
        }
        false
    }

    async fn execute_verification(
        &self,
        proposal: ToolProposal,
        cancel: CancellationToken,
    ) -> ToolOutcome {
        if !self.policy.verify_enabled {
            return ToolOutcome::Denied {
                reason: "verification command execution is disabled".into(),
            };
        }
        let Some(profile_id) = proposal
            .arguments
            .get("profile_id")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutcome::Denied {
                reason: "invalid arguments for run_verification: expected non-empty 'profile_id'"
                    .into(),
            };
        };

        if self.is_blocked_by_prior_unknown_verify(&proposal.call_id, profile_id) {
            return ToolOutcome::Failed {
                reason: "unconfirmed prior verification (state=Unknown) requires reconciliation \
                         and will not be replayed automatically"
                    .into(),
            };
        }

        let outcome = self
            .verify_host
            .run_verification(
                &self.run_id,
                &self.thread_id,
                &self.project_id,
                &self.checkout,
                0,
                &proposal.call_id,
                profile_id,
                cancel,
            )
            .await;

        map_verification_outcome(outcome)
    }
}

fn map_verification_outcome(outcome: VerificationOutcome) -> ToolOutcome {
    match outcome {
        VerificationOutcome::Passed { exit_code, stdout, stderr, truncated } => ToolOutcome::Completed {
            content: json!({ "status": "passed", "exit_code": exit_code, "stdout": stdout, "stderr": stderr, "truncated": truncated }).to_string(),
            truncated,
        },
        VerificationOutcome::ExitFailed { exit_code, stdout, stderr, truncated } => ToolOutcome::Failed {
            reason: json!({ "status": "exit_failed", "exit_code": exit_code, "stdout": stdout, "stderr": stderr, "truncated": truncated }).to_string(),
        },
        VerificationOutcome::TimedOut { stdout, stderr, truncated } => ToolOutcome::Failed {
            reason: json!({ "status": "timed_out", "stdout": stdout, "stderr": stderr, "truncated": truncated }).to_string(),
        },
        VerificationOutcome::Denied { reason } => ToolOutcome::Denied { reason },
        VerificationOutcome::Cancelled { .. } => ToolOutcome::Cancelled,
        VerificationOutcome::Unknown { reason } => ToolOutcome::Failed { reason: format!("unknown: {reason}") },
    }
}

#[async_trait]
impl HostPort for CodingHostPort {
    async fn execute_tool(&self, proposal: ToolProposal, cancel: CancellationToken) -> ToolOutcome {
        if cancel.is_cancelled() {
            return ToolOutcome::Cancelled;
        }
        match proposal.name.as_str() {
            "read_file" => self.execute_read_with_revision(proposal, cancel).await,
            "edit_file" => {
                if !self.policy.edit_enabled {
                    return self.edit_host.execute_tool(proposal, cancel).await;
                }
                if self.is_blocked_by_prior_unknown_edit(&proposal) {
                    return ToolOutcome::Failed {
                        reason: "unconfirmed prior edit (state=Unknown) requires reconciliation \
                                 and will not be replayed automatically"
                            .into(),
                    };
                }
                self.edit_host.execute_tool(proposal, cancel).await
            }
            "run_verification" => self.execute_verification(proposal, cancel).await,
            _ => self.edit_host.execute_tool(proposal, cancel).await,
        }
    }
}
