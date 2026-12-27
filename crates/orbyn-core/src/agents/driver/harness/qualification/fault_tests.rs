use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, HarnessEvent, HostPort, ModelTransport,
    NoToolsHost, ProviderProfile, ProviderProtocol, ReconciliationAction, StepReceiptKey,
    StepReceiptState, ToolOutcome, ToolProposal, TurnInput, TurnLimits, TurnOutcome,
    VerificationState, run_turn_with_host,
};
use orbyn_store::Store;
use serde_json::json;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::fixtures::{CountingCmdGate, QualFixture, StaticEditGate, verify_calc_profile};
use crate::agents::driver::harness::crew_delegation::{
    CrewDelegationCoordinator, CrewDelegationPolicy, CrewJobContext, CrewJobOutcome,
    CrewJobProposal, CrewJobStatus, CrewWorkerExecutor, DelegationPlan,
};
use crate::agents::driver::harness::{
    ApprovedEditHostPort, BoundedVerificationHost, CommandApprovalGate, EditApprovalGate,
    HostConfinementCapability, MemoryHarnessCredentialResolver, OpenAiChatTransport,
    StepReceiptCoordinator,
};

struct CancellableWorker {
    active: Arc<AtomicUsize>,
    started: Arc<Notify>,
}

struct ActiveDropGuard(Arc<AtomicUsize>);
impl Drop for ActiveDropGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl CrewWorkerExecutor for CancellableWorker {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        self.active.fetch_add(1, Ordering::SeqCst);
        let _guard = ActiveDropGuard(Arc::clone(&self.active));
        self.started.notify_one();
        ctx.cancel.cancelled().await;
        CrewJobOutcome::Cancelled
    }
}

#[tokio::test]
async fn fault_edit_denial_produces_zero_unauthorized_writes() {
    let initial = "pub fn add(a: i32, b: i32) -> i32 { a - b }\n";
    let fx = QualFixture::new(initial);
    let rev = fx.calc_rev();

    let edit_host = ApprovedEditHostPort::new(
        Arc::clone(&fx.store),
        fx.project_id.clone(),
        fx.run_id.clone(),
        fx.thread_id.clone(),
        fx.checkout.clone(),
        StaticEditGate::deny(),
    )
    .with_edit_enabled(true);

    let outcome = edit_host
        .execute_tool(
            ToolProposal {
                call_id: "call-deny-1".into(),
                name: "edit_file".into(),
                arguments: json!({
                    "path": "src/calc.rs",
                    "expected_revision": rev,
                    "old_text": "a - b",
                    "new_text": "a + b"
                }),
            },
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(outcome, ToolOutcome::Denied { .. }),
        "got {outcome:?}"
    );
    assert_eq!(fx.calc_bytes(), initial.as_bytes());
}

#[tokio::test]
async fn fault_stopped_child_worker_cancels_cleanly_with_zero_orphans() {
    let policy = CrewDelegationPolicy {
        max_concurrent_workers: 2,
        allowed_presets: BTreeSet::from(["coder".to_owned()]),
        allowed_repo_paths: vec!["src".to_owned()],
        max_total_cost_usd: 1.0,
        max_depth: 1,
    };
    let active = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let worker = Arc::new(CancellableWorker {
        active: Arc::clone(&active),
        started: Arc::clone(&started),
    });
    let coordinator = CrewDelegationCoordinator::new(policy);
    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();

    let handle = tokio::spawn(async move {
        coordinator
            .execute(
                "run-cancel-1",
                vec![CrewJobProposal {
                    task_id: "worker-1".into(),
                    owner_preset: "coder".into(),
                    branch: "feat/cancel".into(),
                    allowed_write_paths: vec!["src/calc.rs".into()],
                    depends_on: Vec::new(),
                    expected_revisions: BTreeMap::new(),
                    estimated_cost_usd: 0.05,
                    is_trivial: false,
                    depth: 0,
                }],
                worker,
                cancel,
            )
            .await
    });

    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("worker entered");
    assert_eq!(active.load(Ordering::SeqCst), 1);
    cancel_trigger.cancel();

    let plan = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("join timeout")
        .expect("task join")
        .expect("delegation result");
    match plan {
        DelegationPlan::Delegated(report) => {
            assert_eq!(report.jobs.len(), 1);
            assert_eq!(report.jobs[0].status, CrewJobStatus::Cancelled);
        }
        other => panic!("expected Delegated plan, got {other:?}"),
    }
    assert_eq!(active.load(Ordering::SeqCst), 0, "zero orphaned workers");
}

#[tokio::test]
async fn fault_restart_mid_edit_and_command_reconciles_hold_unknown_zero_duplicates() {
    let initial = "pub fn add(a: i32, b: i32) -> i32 { a - b }\n";
    let fx = QualFixture::new(initial);
    let rev = fx.calc_rev();

    let receipts = StepReceiptCoordinator::new(Arc::clone(&fx.store));
    let edit_args = json!({
        "path": "src/calc.rs",
        "expected_revision": rev,
        "old_text": "a - b",
        "new_text": "a + b"
    });
    let edit_key = StepReceiptKey {
        run_id: fx.run_id.clone(),
        step_index: 1,
        call_id: "call-edit-crash".into(),
    };
    let edit_rec = receipts
        .persist_intent(
            edit_key.clone(),
            "edit_file",
            &edit_args,
            1,
            Some(rev.clone()),
        )
        .expect("edit intent");
    receipts
        .mark_dispatched(&edit_key, &edit_rec.request_digest)
        .expect("edit dispatched");

    let profile = verify_calc_profile();
    let verify_args = json!({
        "profile_id": profile.profile_id,
        "executable": profile.executable,
        "args": profile.args,
    });
    let verify_key = StepReceiptKey {
        run_id: fx.run_id.clone(),
        step_index: 2,
        call_id: "call-verify-crash".into(),
    };
    let verify_rec = receipts
        .persist_intent(verify_key.clone(), "verify_command", &verify_args, 1, None)
        .expect("verify intent");
    receipts
        .mark_dispatched(&verify_key, &verify_rec.request_digest)
        .expect("verify dispatched");

    // Simulate restart: reopen Store on same DB and reconcile.
    let reopened = Arc::new(Store::open(&fx.db_path, "qual-epoch-2").expect("reopen"));
    let reopened_receipts = StepReceiptCoordinator::new(Arc::clone(&reopened));
    let actions = reopened_receipts
        .reconcile_run(&fx.run_id)
        .expect("reconcile");
    assert_eq!(actions.len(), 2);
    for action in &actions {
        match action {
            ReconciliationAction::HoldUnknown(rec) => {
                assert_eq!(rec.state, StepReceiptState::Unknown);
            }
            other => panic!("expected HoldUnknown after mid-flight crash, got {other:?}"),
        }
    }

    // Re-submitting the same call_ids must NOT re-execute (zero duplicate effects).
    let edit_gate = StaticEditGate::allow();
    let edit_host = ApprovedEditHostPort::new(
        Arc::clone(&reopened),
        fx.project_id.clone(),
        fx.run_id.clone(),
        fx.thread_id.clone(),
        fx.checkout.clone(),
        Arc::clone(&edit_gate) as Arc<dyn EditApprovalGate>,
    )
    .with_edit_enabled(true)
    .with_step_index(1);
    let replay_edit = edit_host
        .execute_tool(
            ToolProposal {
                call_id: "call-edit-crash".into(),
                name: "edit_file".into(),
                arguments: edit_args,
            },
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(replay_edit, ToolOutcome::Failed { .. }));
    assert_eq!(edit_gate.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fx.calc_bytes(), initial.as_bytes());

    let cmd_gate = CountingCmdGate::new();
    let verify_host = BoundedVerificationHost::new(
        Arc::clone(&reopened),
        HostConfinementCapability::Supported {
            backend: "test-confined".into(),
        },
        Arc::clone(&cmd_gate) as Arc<dyn CommandApprovalGate>,
    )
    .with_commands_enabled(true)
    .with_data_dir(fx.data_dir.clone())
    .with_profile(profile);
    let replay_verify = verify_host
        .run_verification(
            &fx.run_id,
            &fx.thread_id,
            &fx.project_id,
            &fx.checkout,
            2,
            "call-verify-crash",
            "check-calc",
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(
        replay_verify,
        crate::agents::driver::harness::VerificationOutcome::Unknown { .. }
    ));
    assert_eq!(cmd_gate.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn fault_offline_loss_fails_visibly_with_zero_false_successes() {
    // Bind and immediately drop a loopback listener so the port is guaranteed unreachable offline.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    drop(listener);

    let route = format!("http://{addr}/v1/chat/completions");
    let profile = ProviderProfile {
        profile_id: "offline-qual".into(),
        revision: 1,
        name: "Offline Qualification".into(),
        protocol: ProviderProtocol::OpenAiChatCompletions,
        base_url: route,
        normalized_route: String::new(),
        auth_mode: AuthMode::BearerKey,
        credential_ref: Some("qual/API_KEY".into()),
        model_id: "gpt-4o-2024-11-20".into(),
        capabilities: CapabilitySnapshot::default(),
        verification: VerificationState::ToolsVerified,
        explicit_local_trust: true,
        extra_headers: std::collections::BTreeMap::new(),
    };
    let plan = AdmittedProviderPlan::from_profile(&profile, "gpt-4o-2024-11-20", 0)
        .expect("admitted plan");
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    creds.put_bound(
        "qual/API_KEY",
        &plan.normalized_route,
        plan.revision,
        "sk-offline-test-token",
    );
    let transport: Arc<dyn ModelTransport> =
        Arc::new(OpenAiChatTransport::new(plan, creds, Vec::new()).expect("transport"));

    let (tx, mut rx) = mpsc::channel(32);
    let input = TurnInput {
        images: Vec::new(),
        run_id: "run-offline-1".into(),
        thread_id: "thread-offline-1".into(),
        user_prompt: "hello".into(),
        context: String::new(),
        model: Some("gpt-4o-2024-11-20".into()),
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    };
    run_turn_with_host(
        input,
        transport,
        Arc::new(NoToolsHost),
        tx,
        CancellationToken::new(),
    )
    .await;

    let mut terminal = None;
    while let Some(ev) = rx.recv().await {
        if let HarnessEvent::Finished(outcome) = ev {
            terminal = Some(outcome);
        }
    }
    match terminal {
        Some(TurnOutcome::Failed(msg)) => assert!(!msg.is_empty()),
        other => panic!("offline transport must fail visibly, got {other:?}"),
    }
}
