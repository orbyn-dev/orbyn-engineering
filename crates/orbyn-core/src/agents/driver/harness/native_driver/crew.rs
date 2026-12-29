//! Lead-only automatic Crew delegation policy, decision analysis, and governed
//! `delegate_crew` tool host for [`super::OrbynHarnessDriver`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_harness::{HostPort, ToolDefinition, ToolOutcome, ToolProposal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::coding::{CodingModePolicy, PriorReconciliation};
use super::crew_worker::{NativeCrewWorkerExecutor, NativeWorkerEnv};
use crate::agents::driver::harness::crew_delegation::{
    CrewDelegationCoordinator, CrewDelegationError, CrewDelegationPolicy, CrewJobProposal,
    CrewJobStatus, CrewWorkerExecutor, DelegationPlan, HARD_MAX_DELEGATION_DEPTH,
    normalize_repo_path,
};
use crate::agents::driver::harness::receipts::{StepReceiptCoordinator, canonical_request_digest};
use crate::agents::driver::harness::verify_cmd::ApprovedVerificationProfile;
use crate::agents::driver::{EngineEvent, ItemRecord, RunSpec};
use crate::store::Store;

pub const DELEGATE_CREW_TOOL_NAME: &str = "delegate_crew";
const CREW_RECEIPT_TOOL_NAME: &str = "crew_delegate";

pub fn default_crew_delegation_policy() -> CrewDelegationPolicy {
    CrewDelegationPolicy {
        max_concurrent_workers: 4,
        allowed_presets: BTreeSet::from(["builder".into(), "reviewer".into()]),
        allowed_repo_paths: vec![".".into()],
        max_total_cost_usd: 10.0,
        max_depth: HARD_MAX_DELEGATION_DEPTH,
    }
}

pub fn delegate_crew_tool_definition() -> ToolDefinition {
    const SCHEMA: &str = r#"{"type":"object","properties":{"tasks":{"type":"array","items":{"type":"object","properties":{"task_id":{"type":"string"},"prompt":{"type":"string"},"owner_preset":{"type":"string"},"branch":{"type":"string"},"kind":{"type":"string","enum":["read_only","edit","verify"]},"allowed_write_paths":{"type":"array","items":{"type":"string"}},"depends_on":{"type":"array","items":{"type":"string"}},"expected_revisions":{"type":"object","additionalProperties":{"type":"string"}},"estimated_cost_usd":{"type":"number"},"is_trivial":{"type":"boolean"},"depth":{"type":"integer","minimum":0},"verify_profile_id":{"type":"string"}},"required":["task_id"],"additionalProperties":false}}},"required":["tasks"],"additionalProperties":false}"#;
    ToolDefinition {
        name: DELEGATE_CREW_TOOL_NAME.into(),
        description: "Delegate tasks to isolated Crew workers (0 inline, 1 serial, or N parallel)."
            .into(),
        parameters: serde_json::from_str(SCHEMA).unwrap_or_else(|_| json!({"type": "object"})),
    }
}

pub(crate) fn is_delegated_child(spec: &RunSpec) -> bool {
    let o = &spec.options;
    spec.crew_task.is_some()
        || spec.is_channel_bot()
        || o.get("orbyn:delegated_child")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        || o.get("crew_depth")
            .and_then(|v| v.parse::<u8>().ok())
            .is_some_and(|d| d >= 1)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CrewModePolicy {
    pub policy: Option<CrewDelegationPolicy>,
    pub is_child: bool,
}

impl CrewModePolicy {
    pub(crate) fn evaluate(
        driver: Option<&CrewDelegationPolicy>,
        coding: &CodingModePolicy,
        spec: &RunSpec,
    ) -> Self {
        let is_child = is_delegated_child(spec);
        let policy = driver
            .filter(|p| {
                !is_child
                    && coding.edit_enabled
                    && p.max_concurrent_workers > 0
                    && p.effective_max_depth() >= 1
            })
            .cloned();
        Self { policy, is_child }
    }
    pub(crate) fn is_enabled(&self) -> bool {
        self.policy.is_some() && !self.is_child
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DelegatedTaskKind {
    ReadOnly,
    Edit,
    Verify,
}

#[derive(Clone, Debug)]
pub(crate) struct DelegatedTaskSpec {
    pub proposal: CrewJobProposal,
    pub kind: DelegatedTaskKind,
    pub prompt: String,
    pub verify_profile_id: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawTask {
    task_id: String,
    prompt: Option<String>,
    owner_preset: Option<String>,
    branch: Option<String>,
    kind: Option<DelegatedTaskKind>,
    allowed_write_paths: Vec<String>,
    depends_on: Vec<String>,
    expected_revisions: BTreeMap<String, String>,
    estimated_cost_usd: Option<f64>,
    is_trivial: bool,
    depth: u8,
    verify_profile_id: Option<String>,
}

fn non_empty(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_args(args: &Value) -> Result<Vec<DelegatedTaskSpec>, String> {
    let raw = args.get("tasks").cloned().ok_or("missing 'tasks'")?;
    let tasks: Vec<RawTask> =
        serde_json::from_value(raw).map_err(|e| format!("invalid delegate_crew args: {e}"))?;
    tasks
        .into_iter()
        .map(|t| {
            let id = t.task_id.trim().to_owned();
            if id.is_empty() {
                return Err("delegate_crew task_id must be non-empty".into());
            }
            let kind = t.kind.unwrap_or(
                match (
                    t.verify_profile_id.is_some(),
                    t.allowed_write_paths.is_empty(),
                ) {
                    (true, _) => DelegatedTaskKind::Verify,
                    (false, false) => DelegatedTaskKind::Edit,
                    (false, true) => DelegatedTaskKind::ReadOnly,
                },
            );
            let dp = if matches!(kind, DelegatedTaskKind::Verify) {
                "reviewer"
            } else {
                "builder"
            };
            let proposal = CrewJobProposal {
                owner_preset: non_empty(t.owner_preset.as_deref()).unwrap_or_else(|| dp.into()),
                branch: non_empty(t.branch.as_deref()).unwrap_or_else(|| format!("crew/{id}")),
                allowed_write_paths: t.allowed_write_paths,
                depends_on: t.depends_on,
                expected_revisions: t.expected_revisions,
                estimated_cost_usd: t.estimated_cost_usd.unwrap_or(0.10),
                is_trivial: t.is_trivial,
                depth: t.depth,
                task_id: id.clone(),
            };
            let prompt = non_empty(t.prompt.as_deref())
                .unwrap_or_else(|| format!("Execute '{id}' ({kind:?})."));
            Ok(DelegatedTaskSpec {
                proposal,
                kind,
                prompt,
                verify_profile_id: t.verify_profile_id,
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct DelegationDecisionSummary {
    pub selected_workers: usize,
    pub mode: String,
    pub serialized_conflicts: Vec<(String, String)>,
    pub explanation: String,
}

fn paths_overlap(a: &[String], b: &[String]) -> bool {
    let na: Vec<String> = a.iter().filter_map(|p| normalize_repo_path(p)).collect();
    let nb: Vec<String> = b.iter().filter_map(|p| normalize_repo_path(p)).collect();
    na.iter().any(|pa| {
        nb.iter().any(|pb| {
            pa == "."
                || pb == "."
                || pa == pb
                || pa.starts_with(&format!("{pb}/"))
                || pb.starts_with(&format!("{pa}/"))
        })
    })
}

pub(crate) fn analyze_delegation_decision(
    policy: &CrewDelegationPolicy,
    proposals: &[CrewJobProposal],
) -> DelegationDecisionSummary {
    if proposals.is_empty() || proposals.iter().all(|p| p.is_trivial) {
        let explanation = format!(
            "Selected 0 workers (inline): {} trivial/empty task(s).",
            proposals.len()
        );
        return DelegationDecisionSummary {
            selected_workers: 0,
            mode: "inline".into(),
            serialized_conflicts: vec![],
            explanation,
        };
    }
    let est: f64 = proposals.iter().map(|p| p.estimated_cost_usd).sum();
    let deps = proposals
        .iter()
        .filter(|p| !p.depends_on.is_empty())
        .count();
    let (cap, budget) = (policy.max_concurrent_workers, policy.max_total_cost_usd);
    let mut conflicts = Vec::new();
    for (i, a) in proposals.iter().enumerate() {
        for b in proposals.iter().skip(i + 1) {
            let ord = a.depends_on.contains(&b.task_id) || b.depends_on.contains(&a.task_id);
            if !ord && paths_overlap(&a.allowed_write_paths, &b.allowed_write_paths) {
                conflicts.push((a.task_id.clone(), b.task_id.clone()));
            }
        }
    }
    let mut wave: Vec<&[String]> = Vec::new();
    for r in proposals.iter().filter(|p| p.depends_on.is_empty()) {
        if !wave
            .iter()
            .any(|s| paths_overlap(s, &r.allowed_write_paths))
        {
            wave.push(&r.allowed_write_paths);
        }
    }
    let (w, nc, np) = (wave.len().max(1), conflicts.len(), proposals.len());
    let sel = w.min(cap.max(1));
    let explanation = match (sel <= 1, nc > 0) {
        (true, true) => format!(
            "Selected 1 worker (serial): {nc} conflict(s) (cap={cap}, est=${est:.2}/${budget:.2}); serializing conflicting writes."
        ),
        (true, false) => format!(
            "Selected 1 worker (serial): {np} task(s), {deps} dep(s) (cap={cap}, est=${est:.2}/${budget:.2})."
        ),
        (false, _) => format!(
            "Selected {sel} parallel workers (cap={cap}, est=${est:.2}/${budget:.2}): {w} independent, {deps} dep(s), {nc} conflict(s)."
        ),
    };
    let mode = if sel <= 1 { "serial" } else { "parallel" }.into();
    DelegationDecisionSummary {
        selected_workers: sel,
        mode,
        serialized_conflicts: conflicts,
        explanation,
    }
}

pub(crate) enum CrewExecutorSource {
    Native(Box<NativeWorkerEnv>),
    #[cfg(test)]
    Custom(Arc<dyn CrewWorkerExecutor>),
}

pub(crate) struct CrewDelegationHost {
    store: Arc<Store>,
    run_id: String,
    crew_policy: CrewModePolicy,
    coding_policy: CodingModePolicy,
    verification_profiles: Vec<ApprovedVerificationProfile>,
    events: mpsc::Sender<EngineEvent>,
    prior: PriorReconciliation,
    executor_source: CrewExecutorSource,
    spent_usd: Mutex<f64>,
    seen_task_ids: Mutex<BTreeSet<String>>,
}

impl CrewDelegationHost {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        store: Arc<Store>,
        run_id: String,
        crew_policy: CrewModePolicy,
        coding_policy: CodingModePolicy,
        verification_profiles: Vec<ApprovedVerificationProfile>,
        events: mpsc::Sender<EngineEvent>,
        prior: PriorReconciliation,
        executor_source: CrewExecutorSource,
    ) -> Self {
        Self {
            store,
            run_id,
            crew_policy,
            coding_policy,
            verification_profiles,
            events,
            prior,
            executor_source,
            spent_usd: Mutex::new(0.0),
            seen_task_ids: Mutex::new(BTreeSet::new()),
        }
    }

    async fn emit(&self, id: String, kind: &str, raw: Value, exit_code: Option<i64>) {
        let item = ItemRecord {
            id,
            kind: kind.into(),
            raw,
            exit_code,
        };
        let _ = self.events.send(EngineEvent::Item(item)).await;
    }

    fn validate_batch(
        &self,
        policy: &CrewDelegationPolicy,
        tasks: &[DelegatedTaskSpec],
    ) -> Result<(), String> {
        let (mut ids, mut est) = (BTreeSet::new(), 0.0);
        let seen = self
            .seen_task_ids
            .lock()
            .map_err(|_| "lock poisoned".to_owned())?;
        for t in tasks {
            let p = &t.proposal;
            if !ids.insert(p.task_id.as_str()) || seen.contains(&p.task_id) {
                return Err(format!("duplicate task_id '{}'", p.task_id));
            }
            if p.depth >= policy.effective_max_depth() {
                return Err(format!("nested escalation denied for '{}'", p.task_id));
            }
            if !policy.allowed_presets.contains(&p.owner_preset) {
                return Err(format!("preset '{}' not allowed", p.owner_preset));
            }
            if !p.estimated_cost_usd.is_finite() || p.estimated_cost_usd < 0.0 {
                return Err("invalid estimated_cost_usd".into());
            }
            est += p.estimated_cost_usd;
            if matches!(t.kind, DelegatedTaskKind::ReadOnly) && !p.allowed_write_paths.is_empty() {
                return Err("read_only cannot write".into());
            }
            if matches!(t.kind, DelegatedTaskKind::Verify) {
                if !self.coding_policy.verify_enabled {
                    return Err("verification disabled".into());
                }
                let pid =
                    non_empty(t.verify_profile_id.as_deref()).ok_or("missing verify_profile_id")?;
                let ok = self
                    .verification_profiles
                    .iter()
                    .any(|vp| vp.profile_id == pid && vp.validate().is_ok());
                if !ok {
                    return Err(format!("verification profile '{pid}' not approved"));
                }
            }
        }
        if est > policy.max_total_cost_usd {
            return Err(format!(
                "cost ceiling exceeded: ${est:.4} > ${:.4}",
                policy.max_total_cost_usd
            ));
        }
        Ok(())
    }

    fn prior_unknown_task(&self, proposals: &[CrewJobProposal]) -> Option<String> {
        proposals.iter().find_map(|p| {
            if self.prior.unknown_call_ids.contains(&p.task_id) { return Some(p.task_id.clone()); }
            let args = json!({"task_id": p.task_id, "owner_preset": p.owner_preset, "branch": p.branch, "allowed_write_paths": p.allowed_write_paths, "depends_on": p.depends_on});
            self.prior.unknown_digests.contains(&canonical_request_digest(CREW_RECEIPT_TOOL_NAME, &args, 1, None)).then(|| p.task_id.clone())
        })
    }

    pub(crate) async fn execute(
        &self,
        proposal: ToolProposal,
        cancel: CancellationToken,
    ) -> ToolOutcome {
        if cancel.is_cancelled() {
            return ToolOutcome::Cancelled;
        }
        if self.crew_policy.is_child {
            return ToolOutcome::Denied {
                reason: "nested crew delegation is denied for child workers".into(),
            };
        }
        let Some(mut policy) = self.crew_policy.policy.clone() else {
            return ToolOutcome::Denied {
                reason: "crew delegation is disabled for this run".into(),
            };
        };
        policy.max_total_cost_usd =
            (policy.max_total_cost_usd - self.spent_usd.lock().map(|g| *g).unwrap_or(0.0)).max(0.0);
        let tasks = match parse_args(&proposal.arguments) {
            Ok(t) => t,
            Err(reason) => return ToolOutcome::Denied { reason },
        };
        if let Err(reason) = self.validate_batch(&policy, &tasks) {
            return ToolOutcome::Denied { reason };
        }
        let proposals: Vec<CrewJobProposal> = tasks.iter().map(|t| t.proposal.clone()).collect();
        if let Some(tid) = self.prior_unknown_task(&proposals) {
            let reason = format!(
                "unconfirmed prior crew delegation (state=Unknown) for '{tid}' will not replay"
            );
            let id = format!("{}:crew:blocked:{}", self.run_id, proposal.call_id);
            let ev = json!({"status": "blocked_unknown_replay", "task_id": tid, "reason": reason, "all_succeeded": false});
            self.emit(id, "crewDelegationSummary", ev, Some(1)).await;
            return ToolOutcome::Failed { reason };
        }
        let decision = analyze_delegation_decision(&policy, &proposals);
        let plan_id = format!("{}:crew:plan:{}", self.run_id, proposal.call_id);
        let plan_ev = json!({"call_id": proposal.call_id, "decision": decision, "task_count": proposals.len()});
        self.emit(plan_id, "crewDelegationPlan", plan_ev, None)
            .await;
        let executor: Arc<dyn CrewWorkerExecutor> = match &self.executor_source {
            CrewExecutorSource::Native(env) => Arc::new(NativeCrewWorkerExecutor {
                env: (**env).clone(),
                specs: tasks
                    .into_iter()
                    .map(|t| (t.proposal.task_id.clone(), t))
                    .collect(),
            }),
            #[cfg(test)]
            CrewExecutorSource::Custom(exec) => Arc::clone(exec),
        };
        let ids: Vec<String> = proposals.iter().map(|p| p.task_id.clone()).collect();
        let coord = CrewDelegationCoordinator::new(policy)
            .with_receipts(StepReceiptCoordinator::new(Arc::clone(&self.store)));
        let plan = match coord
            .execute(&self.run_id, proposals, executor, cancel.clone())
            .await
        {
            Ok(plan) => plan,
            Err(CrewDelegationError::ReceiptError(msg)) => {
                return ToolOutcome::Failed {
                    reason: format!("crew delegation receipt error: {msg}"),
                };
            }
            Err(err) => {
                return ToolOutcome::Denied {
                    reason: err.to_string(),
                };
            }
        };
        if let Ok(mut seen) = self.seen_task_ids.lock() {
            seen.extend(ids);
        }
        if cancel.is_cancelled() {
            return ToolOutcome::Cancelled;
        }
        let (summary, ok) = match plan {
            DelegationPlan::InlineNoWorker { task_ids } => (
                json!({"plan": "inline_no_worker", "decision": decision, "task_ids": task_ids, "workers_spawned": 0, "measured_max_concurrent": 0, "total_spend_usd": 0.0, "all_succeeded": true, "children": []}),
                true,
            ),
            DelegationPlan::Delegated(r) => {
                if let Ok(mut g) = self.spent_usd.lock() {
                    *g += r.total_spend_usd;
                }
                let ok = r.unresolved_tasks.is_empty()
                    && r.jobs
                        .iter()
                        .all(|j| matches!(j.status, CrewJobStatus::Completed));
                let children: Vec<Value> = r.jobs.iter().map(|j| {
                    let cid = format!("{}:crew:{}", self.run_id, j.task_id);
                    json!({"child_id": cid, "task_id": j.task_id, "owner": j.owner, "branch": j.branch, "dependencies": j.dependencies, "status": j.status, "observed_revision": j.observed_revision, "verified_result": j.verified_result, "spend_usd": j.spend_usd})
                }).collect();
                (
                    json!({"plan": "delegated", "decision": decision, "workers_spawned": r.workers_spawned, "measured_max_concurrent": r.measured_max_concurrent, "total_spend_usd": r.total_spend_usd, "unresolved_tasks": r.unresolved_tasks, "all_succeeded": ok, "children": children}),
                    ok,
                )
            }
        };
        let sum_id = format!("{}:crew:summary:{}", self.run_id, proposal.call_id);
        let code = Some(i64::from(!ok));
        self.emit(sum_id, "crewDelegationSummary", summary.clone(), code)
            .await;
        let body = summary.to_string();
        if ok {
            ToolOutcome::Completed {
                content: body,
                truncated: false,
            }
        } else {
            ToolOutcome::Failed { reason: body }
        }
    }
}

pub(crate) struct LeadCrewHostPort(pub Arc<dyn HostPort>, pub CrewDelegationHost);

#[async_trait]
impl HostPort for LeadCrewHostPort {
    async fn execute_tool(&self, proposal: ToolProposal, cancel: CancellationToken) -> ToolOutcome {
        if proposal.name == DELEGATE_CREW_TOOL_NAME {
            return self.1.execute(proposal, cancel).await;
        }
        self.0.execute_tool(proposal, cancel).await
    }
}
