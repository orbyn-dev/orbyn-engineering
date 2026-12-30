//! Fixtures and deterministic mock evaluators for `six_workflows_tests`.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use async_trait::async_trait;
use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceMode, AutonomousTriggerOutcome, AutonomousWorkflow,
    FutureStateFaultMode, FutureStateOperation, FutureStateProfileVersion,
    FutureStateRehearsalRequest, FutureStateScenarioKind, ProviderHoldReason,
    RealityComplexityMeasuredCheck, RealityComplexityRequest, RecordDecisionRequest,
    SetMaintenancePolicyRequest, StartRealityRunRequest,
};
use serde_json::json;
use tokio::sync::watch;

use super::autonomous_pilot_support::{PilotEnv, PilotRunner};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::crew::counterexamples::immunity::{
    ComponentCapability, ConfirmedFixEvent, ExecutionTrace, ImmunityRule, ImmunityTargetEvaluator,
    OwnerSlot, RulePattern, ScheduleKind, Terminal, TransferSchedule,
};
use crate::error::{CoreError, Result};
use crate::testing::{git, run_git};
use crate::util::sha256_hex;

const BASE_RS: &str = "fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(1); } i += 1; } Err(\"x\") }\nfn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(2); } i += 1; } Err(\"x\") }\n";
const CALLS_RS: &str = "fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 1) }\nfn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 2) }\n";
const HELPER_RS: &str = "pub fn retry(c: bool, n: u32, ok: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(ok); } i += 1; } Err(\"x\") }\n";
const SHORTCUT_RS: &str = "fn fetch_user(_c: bool, _n: u32) -> Result<u32, &'static str> { Ok(1) }\nfn fetch_orders(_c: bool, _n: u32) -> Result<u32, &'static str> { Ok(2) }\n";

pub(super) struct BridgeDriver(pub(super) Arc<PilotRunner>);

#[async_trait]
impl EngineDriver for BridgeDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "alpha".into(),
            name: "Alpha".into(),
            tier: orbyn_contracts::EngineTier::Acp,
            capabilities: orbyn_contracts::EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: true,
                managed: true,
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }
    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: std::env::current_exe().ok(),
            version: Some("1".into()),
            auth: Some(orbyn_contracts::AuthState::NotApplicable),
            ..Default::default()
        }
    }
    async fn models(&self) -> Result<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }
    async fn start_run(
        &self,
        _: RunSpec,
        _: tokio::sync::mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        if self.0.auto_fix.load(Ordering::SeqCst) {
            self.0.pass.store(true, Ordering::SeqCst);
        }
        Err(CoreError::Invalid("unexpected".into()))
    }
}

pub(super) struct MockImmunityEval {
    pub(super) reproduce_failure: bool,
}

#[async_trait]
impl ImmunityTargetEvaluator for MockImmunityEval {
    async fn execute(
        &self,
        s: &TransferSchedule,
        _: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace> {
        let fail = self.reproduce_failure && s.kind == ScheduleKind::StaleCompletionAttack;
        let owner = if s.kind == ScheduleKind::NegativeControl || fail {
            OwnerSlot::Initial
        } else {
            OwnerSlot::Current
        };
        Ok(ExecutionTrace {
            terminal: Terminal::Completed,
            reported_violation: false,
            events: vec![(owner, Some(owner), fail)],
        })
    }
}

pub(super) fn configure_all_workflows(env: &PilotEnv, mode: AutonomousMaintenanceMode) {
    let mut req: SetMaintenancePolicyRequest = serde_json::from_value(json!({
        "mode": mode,
        "enabledWorkflows": [
            "counterexamples", "bug_immunity", "future_state_simulator",
            "intent_debugger", "complexity_reduction", "time_machine"
        ],
        "allowedPaths": ["crates/", "src/", "cache.rs"],
        "allowedTools": ["cargo_test"],
        "allowedRoles": ["builder", "reviewer"],
        "approvedRunnerDigest": "pilot-digest",
        "maxConcurrency": 4,
        "timeBudgetSecs": 1200,
        "costBudgetCents": 1000
    }))
    .unwrap();
    req.continuous_interval_secs = (mode == AutonomousMaintenanceMode::Continuous).then_some(60);
    env.core
        .set_autonomous_maintenance_policy(&env.project, req, "person")
        .unwrap();
}

pub(super) fn immunity_rule(id: &str, rev: &str) -> ImmunityRule {
    ImmunityRule::extract(
        id,
        "Ownership handoff guard",
        "voice",
        rev,
        RulePattern::OwnershipHandoff,
    )
    .unwrap()
}

pub(super) fn immunity_event(rule_id: &str, rev: &str, fix_commit: &str) -> ConfirmedFixEvent {
    ConfirmedFixEvent {
        rule_id: rule_id.into(),
        source_revision: rev.into(),
        fix_commit: fix_commit.into(),
        source_component: "voice".into(),
        candidate_targets: vec![ComponentCapability {
            component_id: "crew_handoff".into(),
            owner_token_kind: "epoch".into(),
            start_op: "start".into(),
            transfer_op: "transfer".into(),
            complete_op: "complete".into(),
            state_probe_op: "probe".into(),
        }],
    }
}

fn git_head(dir: &Path) -> String {
    String::from_utf8(git(dir, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned()
}

fn commit_file(dir: &Path, file: &str, content: &str, msg: &str) -> String {
    if let Some(parent) = dir.join(file).parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(dir.join(file), content).unwrap();
    run_git(dir, &["add", file]);
    run_git(dir, &["commit", "-q", "-m", msg]);
    git_head(dir)
}

pub(super) fn setup_complexity_run(env: &PilotEnv) -> String {
    let dir = &env.project_dir;
    let base_rev = commit_file(dir, "src/client.rs", BASE_RS, "baseline-complexity");
    run_git(dir, &["checkout", "-q", "-b", "cand-helper", "main"]);
    commit_file(dir, "src/client.rs", CALLS_RS, "extract-helper-calls");
    commit_file(dir, "src/helper.rs", HELPER_RS, "extract-helper");
    run_git(dir, &["checkout", "-q", "-b", "cand-shortcut", "main"]);
    commit_file(dir, "src/client.rs", SHORTCUT_RS, "unsafe-shortcut");
    run_git(dir, &["checkout", "-q", "main"]);

    let req: StartRealityRunRequest = serde_json::from_value(json!({
        "title": "Client retry simplification",
        "requirement": "Reduce branching without losing cancellation",
        "baseRevision": base_rev,
        "fixtureDigest": sha256_hex(b"complexity-fixture"),
        "criteria": {},
        "timeBudgetSecs": 600,
        "spendBudgetCents": 0,
        "candidates": [
            { "label": "helper", "worktreeBranch": "cand-helper" },
            { "label": "shortcut", "worktreeBranch": "cand-shortcut" }
        ]
    }))
    .unwrap();
    env.core
        .create_reality_run(&env.project, req, "person")
        .unwrap()
        .id
}

pub(super) fn setup_cache_history_and_decision(env: &PilotEnv) -> (String, String, String) {
    let dir = &env.project_dir;
    commit_file(dir, "pipeline.rs", "fn r() {\n init();\n}\n", "base-pipe");
    let cache_c = commit_file(dir, "cache.rs", "fn get() -> i32 { 1 }\n", "add-cache");
    commit_file(dir, "search.rs", "fn q() -> bool { true }\n", "add-search");
    let head = commit_file(
        dir,
        "cache.rs",
        "fn get() -> i32 { 2 }\nfn export() -> i32 { get() }\n",
        "add-export",
    );
    let req: RecordDecisionRequest = serde_json::from_value(json!({
        "domain": "caching",
        "settingKey": "read_cache_ttl",
        "title": "Cache reads while upstream limit is 100 req/min",
        "ruleSummary": "Cache reads locally",
        "choiceKind": "cache",
        "rationale": "Upstream ceiling 100 req/min",
        "sourceKind": "person_direct",
        "sourceRefId": "ADR-042",
        "originRevision": head,
        "scopes": [{ "scopeKind": "repo_path", "scopeValue": "cache.rs" }]
    }))
    .unwrap();
    let dec = env.core.crew_record_decision(&env.project, req).unwrap();
    (cache_c, head, dec.id)
}

pub(super) fn complexity_checks() -> RealityComplexityRequest {
    let mk =
        |cand: &str, cancel: bool, ms: u64, failed: Vec<String>| RealityComplexityMeasuredCheck {
            candidate: cand.into(),
            functional_passed: true,
            cancellation_passed: cancel,
            checks_disagreed: false,
            coverage_complete: true,
            elapsed_ms: ms,
            timeout_budget_ms: Some(1_000),
            failed_checks: failed,
        };
    RealityComplexityRequest {
        min_decision_reduction_pct: Some(20),
        candidate_branches: None,
        touched_paths: None,
        measured_checks: Some(vec![
            mk("cand-helper", true, 40, vec![]),
            mk("cand-shortcut", false, 15, vec!["cancel".into()]),
        ]),
        budget_ms: Some(15_000),
    }
}

pub(super) fn late_write_rehearsal_req(head: &str) -> FutureStateRehearsalRequest {
    let v1 = FutureStateProfileVersion {
        version: 1,
        min_compatible_version: 1,
    };
    let v2 = FutureStateProfileVersion {
        version: 2,
        min_compatible_version: 2,
    };
    FutureStateRehearsalRequest {
        seed: 6037,
        scenario_kind: FutureStateScenarioKind::CustomOperations,
        operations: vec![
            FutureStateOperation::SeedProfile {
                version: v1,
                choice: "owner-initial".into(),
            },
            FutureStateOperation::Upgrade { to_version: v2 },
            FutureStateOperation::InterruptWrite {
                pending_choice: "handoff-late-write".into(),
            },
            FutureStateOperation::Reopen { as_version: v2 },
        ],
        fault_mode: Some(FutureStateFaultMode::LostUpdateOnInterrupt),
        source_revision: Some(head.to_owned()),
        target_revision: Some(head.to_owned()),
        max_steps: Some(8),
        budget_ms: Some(10_000),
    }
}

pub(super) fn assert_briefing_six_workflows(env: &PilotEnv, head: &str) {
    env.core.record_provisional_execution_spend(
        &env.project,
        None,
        "spend-only-run",
        head,
        AutonomousJobStatus::Completed,
        2,
        2,
    );
    let briefing = env.core.crew_return_briefing(&env.project).unwrap();
    let titles: Vec<&str> = briefing
        .verified_outcomes
        .iter()
        .map(|i| i.title.as_str())
        .collect();
    for expected in [
        "Autonomous Counterexamples",
        "Autonomous Bug Immunity",
        "Autonomous Future-State Simulator",
        "Autonomous Intent Debugger",
        "Autonomous Complexity Reduction",
        "Autonomous Time Machine",
    ] {
        assert!(
            titles.iter().any(|t| t.starts_with(expected)),
            "missing {expected} in {titles:?}"
        );
    }
    assert!(
        !briefing
            .verified_outcomes
            .iter()
            .any(|i| i.id.starts_with("prov-exec:"))
    );
}

async fn cont_tick(env: &PilotEnv, wf: AutonomousWorkflow, secs: u64) -> AutonomousTriggerOutcome {
    env.core
        .run_continuous_revalidation_tick(&env.project, wf, Some(secs))
        .await
        .unwrap()
}

pub(super) async fn assert_continuous_mode_and_holds(env: &PilotEnv) {
    assert_eq!(
        cont_tick(env, AutonomousWorkflow::FutureStateSimulator, 60)
            .await
            .status,
        AutonomousJobStatus::Blocked
    );

    configure_all_workflows(env, AutonomousMaintenanceMode::Continuous);
    let fs1 = cont_tick(env, AutonomousWorkflow::FutureStateSimulator, 120).await;
    let fs1_dup = cont_tick(env, AutonomousWorkflow::FutureStateSimulator, 150).await;
    let fs2 = cont_tick(env, AutonomousWorkflow::FutureStateSimulator, 180).await;
    assert_eq!(
        (fs1.decision.as_str(), fs1.status),
        ("admit", AutonomousJobStatus::Completed)
    );
    assert_eq!(
        (fs1_dup.decision.as_str(), fs1_dup.job_key.as_ref()),
        ("coalesce_duplicate", fs1.job_key.as_ref())
    );
    assert_eq!(
        (fs2.decision.as_str(), fs2.status),
        ("admit", AutonomousJobStatus::Completed)
    );
    assert_ne!(fs1.job_key, fs2.job_key);

    let cx_tick = cont_tick(env, AutonomousWorkflow::Counterexamples, 240).await;
    assert!(cx_tick.provisional_only);
    let briefing = env.core.crew_return_briefing(&env.project).unwrap();
    assert!(
        briefing
            .verified_outcomes
            .iter()
            .any(|i| Some(&i.id) == fs1.job_key.as_ref())
    );
    assert!(
        !briefing
            .verified_outcomes
            .iter()
            .any(|i| Some(&i.id) == cx_tick.job_key.as_ref())
    );

    let hold = env
        .core
        .store
        .record_crew_provider_hold(
            &env.project,
            "alpha",
            "default",
            ProviderHoldReason::RateLimit,
            "2099-01-01T00:00:00Z",
            "test",
        )
        .unwrap();
    assert_eq!(
        cont_tick(env, AutonomousWorkflow::FutureStateSimulator, 300)
            .await
            .status,
        AutonomousJobStatus::Deferred
    );
    env.core
        .store
        .clear_crew_provider_hold(&env.project, &hold.id, "test")
        .unwrap();
    env.core
        .revoke_autonomous_maintenance(&env.project, "person")
        .unwrap();
    assert_eq!(
        cont_tick(env, AutonomousWorkflow::FutureStateSimulator, 300)
            .await
            .status,
        AutonomousJobStatus::Blocked
    );
}
