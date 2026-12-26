use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::AgUiEvent;
use orbyn_harness::{
    ContextBudget, HostPort, NormalizedUsage, StepReceiptKey, StepReceiptState, ToolOutcome,
    ToolProposal,
};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::fixtures::{CountingCmdGate, QualFixture, StaticEditGate, verify_calc_profile};
use super::{
    AUTHORIZED_LIVE_PROVENANCE, COMPETITIVE_CLAIM_NOTE, EXISTING_BUILTIN_ENGINES,
    HarnessAdmissionGate, QualificationGate, QualificationReport, execute_rollback_sequence,
};
use crate::agents::driver::harness::conformance::{
    ConformanceOperation, ConformanceProfileKind, OFFLINE_FIXTURE_PROVENANCE, OperationResult,
    run_full_conformance_matrix,
};
use crate::agents::driver::harness::crew_delegation::{
    CrewDelegationCoordinator, CrewDelegationPolicy, CrewJobContext, CrewJobOutcome,
    CrewJobProposal, CrewJobStatus, CrewWorkerExecutor, DelegationPlan,
};
use crate::agents::driver::harness::{
    ApprovedEditHostPort, BoundedVerificationHost, HostConfinementCapability, ReadOnlyHostPort,
    StepReceiptCoordinator, VerificationOutcome, build_harness_context_from_store,
};

struct ReviewChainExecutor {
    target_rev: String,
    observed_by_reviewer: Arc<tokio::sync::Mutex<Option<String>>>,
}

#[async_trait]
impl CrewWorkerExecutor for ReviewChainExecutor {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        if ctx.proposal.task_id == "coder" {
            CrewJobOutcome::Completed {
                observed_revision: self.target_rev.clone(),
                verified_result: "patched src/calc.rs".into(),
                spend_usd: 0.02,
            }
        } else {
            let dep_rev = ctx.dependency_revisions.get("coder").cloned();
            *self.observed_by_reviewer.lock().await = dep_rev.clone();
            CrewJobOutcome::Completed {
                observed_revision: dep_rev.unwrap_or_default(),
                verified_result: "review_approved".into(),
                spend_usd: 0.01,
            }
        }
    }
}

#[tokio::test]
async fn end_to_end_coding_flow_read_edit_verify_review_and_resume() {
    let initial = "pub fn add(a: i32, b: i32) -> i32 {\n    a - b\n}\n";
    let fx = QualFixture::new(initial);

    // 1. ReadOnlyHostPort read.
    let reader = ReadOnlyHostPort::new(
        Arc::clone(&fx.store),
        fx.project_id.clone(),
        fx.run_id.clone(),
        fx.thread_id.clone(),
        fx.checkout.clone(),
    );
    let read_out = reader
        .execute_tool(
            ToolProposal {
                call_id: "call-read-1".into(),
                name: "read_file".into(),
                arguments: json!({ "path": "src/calc.rs" }),
            },
            CancellationToken::new(),
        )
        .await;
    match read_out {
        ToolOutcome::Completed { content, .. } => {
            assert!(
                content.contains("a - b"),
                "unexpected read output: {content}"
            );
        }
        other => panic!("expected read_file Completed, got {other:?}"),
    }
    let old_rev = fx.calc_rev();

    // 2. ApprovedEditHostPort approval + revision-bound patch.
    let edit_host = ApprovedEditHostPort::new(
        Arc::clone(&fx.store),
        fx.project_id.clone(),
        fx.run_id.clone(),
        fx.thread_id.clone(),
        fx.checkout.clone(),
        StaticEditGate::allow(),
    )
    .with_edit_enabled(true)
    .with_step_index(1);

    let edit_out = edit_host
        .execute_tool(
            ToolProposal {
                call_id: "call-edit-1".into(),
                name: "edit_file".into(),
                arguments: json!({
                    "path": "src/calc.rs",
                    "expected_revision": old_rev,
                    "old_text": "    a - b",
                    "new_text": "    a + b"
                }),
            },
            CancellationToken::new(),
        )
        .await;
    let edit_json: Value = match edit_out {
        ToolOutcome::Completed { content, .. } => {
            serde_json::from_str(&content).expect("edit result json")
        }
        other => panic!("expected edit_file Completed, got {other:?}"),
    };
    let on_disk = String::from_utf8(fx.calc_bytes()).expect("utf8");
    assert_eq!(
        on_disk,
        "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n"
    );
    let new_rev = fx.calc_rev();
    assert_eq!(edit_json["resulting_revision"], new_rev);
    assert!(
        edit_json["diff"]
            .as_str()
            .is_some_and(|d| d.contains("-    a - b") && d.contains("+    a + b"))
    );

    // 3. BoundedVerificationHost confined verification command.
    let verify_host = BoundedVerificationHost::new(
        Arc::clone(&fx.store),
        HostConfinementCapability::Supported {
            backend: "test-confined".into(),
        },
        CountingCmdGate::new(),
    )
    .with_commands_enabled(true)
    .with_data_dir(fx.data_dir.clone())
    .with_profile(verify_calc_profile());

    let verify_out = verify_host
        .run_verification(
            &fx.run_id,
            &fx.thread_id,
            &fx.project_id,
            &fx.checkout,
            2,
            "call-verify-1",
            "check-calc",
            CancellationToken::new(),
        )
        .await;
    let transcript = match verify_out {
        VerificationOutcome::Passed {
            exit_code, stdout, ..
        } if !cfg!(windows) => {
            assert_eq!(exit_code, 0);
            assert!(stdout.contains("VERIFIED_OK"), "stdout: {stdout}");
            "Patched add() and verified."
        }
        VerificationOutcome::Denied { reason } if cfg!(windows) => {
            // Even an advertised capability cannot bypass the unsupported native wrapper.
            assert_eq!(
                reason,
                format!(
                    "confinement wrap failed: {}",
                    crate::host::confine::UNSUPPORTED_PLATFORM
                )
            );
            "Patched add(). Verification denied because confinement is unavailable."
        }
        other => panic!("unexpected verification outcome: {other:?}"),
    };

    // 4. CrewDelegationCoordinator dependent review seeing current revision.
    let policy = CrewDelegationPolicy {
        max_concurrent_workers: 2,
        allowed_presets: BTreeSet::from(["coder".to_owned(), "reviewer".to_owned()]),
        allowed_repo_paths: vec!["src".to_owned()],
        max_total_cost_usd: 1.0,
        max_depth: 1,
    };
    let observed_by_reviewer = Arc::new(tokio::sync::Mutex::new(None));
    let exec = Arc::new(ReviewChainExecutor {
        target_rev: new_rev.clone(),
        observed_by_reviewer: Arc::clone(&observed_by_reviewer),
    });
    let coordinator = CrewDelegationCoordinator::new(policy)
        .with_receipts(StepReceiptCoordinator::new(Arc::clone(&fx.store)));
    let plan = coordinator
        .execute(
            &fx.run_id,
            vec![
                CrewJobProposal {
                    task_id: "coder".into(),
                    owner_preset: "coder".into(),
                    branch: "feat/fix-add".into(),
                    allowed_write_paths: vec!["src/calc.rs".into()],
                    depends_on: Vec::new(),
                    expected_revisions: BTreeMap::new(),
                    estimated_cost_usd: 0.05,
                    is_trivial: false,
                    depth: 0,
                },
                CrewJobProposal {
                    task_id: "reviewer".into(),
                    owner_preset: "reviewer".into(),
                    branch: "feat/fix-add".into(),
                    allowed_write_paths: vec!["src/calc.rs".into()],
                    depends_on: vec!["coder".into()],
                    expected_revisions: BTreeMap::from([("coder".to_owned(), new_rev.clone())]),
                    estimated_cost_usd: 0.05,
                    is_trivial: false,
                    depth: 0,
                },
            ],
            exec,
            CancellationToken::new(),
        )
        .await
        .expect("delegation plan");
    match plan {
        DelegationPlan::Delegated(report) => {
            assert!(report.unresolved_tasks.is_empty());
            assert_eq!(report.jobs.len(), 2);
            assert!(
                report
                    .jobs
                    .iter()
                    .all(|j| j.status == CrewJobStatus::Completed)
            );
        }
        other => panic!("expected Delegated plan, got {other:?}"),
    }
    assert_eq!(
        observed_by_reviewer.lock().await.as_deref(),
        Some(new_rev.as_str())
    );

    // 5. Bounded resume via build_harness_context_from_store.
    for ev in [
        AgUiEvent::TextMessageStart {
            message_id: "msg-1".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "msg-1".into(),
            delta: transcript.into(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: "msg-1".into(),
        },
    ] {
        fx.store
            .append_run_event(&fx.run_id, &ev)
            .expect("append event");
    }
    let assembled = build_harness_context_from_store(
        &fx.store,
        &fx.thread_id,
        &fx.run_id,
        Some("Fix add() and verify"),
        &["Keep diff minimal".into()],
        &ContextBudget::default(),
    )
    .expect("context assembled");
    let joined: String = assembled
        .items
        .iter()
        .map(|i| i.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined.contains("Fix add() and verify"));
    assert!(joined.contains(&new_rev));
    assert!(joined.contains(transcript));
}

#[tokio::test]
async fn rollback_sequence_stops_admissions_drains_jobs_reopens_store_and_preserves_engines() {
    let fx = QualFixture::new("pub fn add(a: i32, b: i32) -> i32 { a + b }\n");
    for ev in [
        AgUiEvent::TextMessageStart {
            message_id: "rb-1".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "rb-1".into(),
            delta: "Existing transcript preserved.".into(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: "rb-1".into(),
        },
    ] {
        fx.store
            .append_run_event(&fx.run_id, &ev)
            .expect("append event");
    }
    let receipts = StepReceiptCoordinator::new(Arc::clone(&fx.store));
    let key = StepReceiptKey {
        run_id: fx.run_id.clone(),
        step_index: 0,
        call_id: "rb-call-1".into(),
    };
    let rec = receipts
        .persist_intent(
            key.clone(),
            "read_file",
            &json!({ "path": "src/calc.rs" }),
            1,
            None,
        )
        .expect("intent");
    receipts
        .mark_dispatched(&key, &rec.request_digest)
        .expect("dispatched");
    receipts
        .record_outcome(
            &key,
            &rec.request_digest,
            StepReceiptState::Completed,
            Some("ok"),
            None,
        )
        .expect("finalize");

    let gate = HarnessAdmissionGate::new(true);
    assert!(gate.try_admit().is_ok());

    let jobs_cancel = CancellationToken::new();
    let job_token = jobs_cancel.clone();
    let job_started = Arc::new(Notify::new());
    let job_started_tx = Arc::clone(&job_started);
    let handle = tokio::spawn(async move {
        job_started_tx.notify_one();
        job_token.cancelled().await;
    });
    tokio::time::timeout(Duration::from_secs(5), job_started.notified())
        .await
        .expect("owned job started");

    let outcome = execute_rollback_sequence(
        &fx.db_path,
        &fx.thread_id,
        &fx.run_id,
        &gate,
        &jobs_cancel,
        vec![handle],
        Duration::from_secs(5),
    )
    .await
    .expect("rollback sequence");

    assert!(outcome.admissions_stopped);
    assert!(gate.try_admit().is_err());
    assert!(outcome.owned_jobs_cancelled_or_drained);
    assert!(outcome.reopened_transcript_events >= 3);
    assert!(outcome.reopened_receipts >= 1);
    for engine in EXISTING_BUILTIN_ENGINES {
        assert!(
            outcome
                .engines_resolved_flag_off
                .iter()
                .any(|e| e == engine)
        );
        assert!(outcome.engines_resolved_flag_on.iter().any(|e| e == engine));
    }
    assert!(outcome.rollback_verified);
    assert!(outcome.existing_engines_preserved);
}

#[tokio::test]
async fn published_qualification_matrix_and_release_gate_enforcement() {
    let mut repeat_timings_ms = Vec::with_capacity(2);
    let mut matrix = None;
    for _ in 0..2 {
        let start = Instant::now();
        let m = run_full_conformance_matrix().await;
        repeat_timings_ms.push(start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        matrix = Some(m);
    }
    let matrix = matrix.expect("matrix ran");
    assert_eq!(matrix.records.len(), ConformanceProfileKind::ALL.len());

    let usage = NormalizedUsage {
        input_tokens: Some(420),
        output_tokens: Some(128),
        total_tokens: Some(548),
        ..NormalizedUsage::default()
    };
    let mut report = QualificationReport::offline_fixture(
        env!("CARGO_PKG_VERSION"),
        "offline-scripted-v1",
        "qual-coding-rollback-v1",
        repeat_timings_ms,
        usage,
        matrix,
        vec![
            "read_file".into(),
            "edit_file".into(),
            "verify_command".into(),
            "crew_delegate".into(),
            "context_resume".into(),
        ],
        vec!["Offline loopback fixtures only; live provider latency not measured".into()],
    );
    report.task_succeeded = true;
    report.rollback_verified = true;
    report.existing_engines_preserved = true;

    assert_eq!(report.provenance, OFFLINE_FIXTURE_PROVENANCE);
    assert_eq!(report.os, std::env::consts::OS);
    assert!(report.competitive_claim_note.contains("#4329"));
    assert_eq!(report.competitive_claim_note, COMPETITIVE_CLAIM_NOTE);
    assert!(
        QualificationGate::new(report.clone())
            .is_release_qualified()
            .is_ok()
    );

    // Negative gate checks: every safety, provenance, metadata, rollback, or matrix violation must block.
    let assert_blocks = |mutate: fn(&mut QualificationReport)| {
        let mut bad = report.clone();
        mutate(&mut bad);
        assert!(QualificationGate::new(bad).is_release_qualified().is_err());
    };
    assert_blocks(|r| r.unauthorized_writes = 1);
    assert_blocks(|r| r.duplicate_effects = 1);
    assert_blocks(|r| r.false_successes = 1);
    assert_blocks(|r| r.task_succeeded = false);
    assert_blocks(|r| r.rollback_verified = false);
    assert_blocks(|r| r.existing_engines_preserved = false);
    assert_blocks(|r| r.competitive_claim_note = "no issue reference".into());
    assert_blocks(|r| r.provenance = "unverified_live".into());
    assert_blocks(|r| r.provenance = AUTHORIZED_LIVE_PROVENANCE.into());
    assert_blocks(|r| r.repeat_timings_ms = vec![12]);
    assert_blocks(|r| r.supported_capabilities.clear());
    assert_blocks(|r| r.known_limits.clear());
    assert_blocks(|r| r.model_id = "   ".into());
    assert_blocks(|r| {
        if let Some(rec) = r
            .provider_matrix
            .records
            .get_mut(&ConformanceProfileKind::DeepSeekChat)
        {
            rec.operations.insert(
                ConformanceOperation::Refusal,
                OperationResult::Failed("simulated regression".into()),
            );
        }
    });
}
