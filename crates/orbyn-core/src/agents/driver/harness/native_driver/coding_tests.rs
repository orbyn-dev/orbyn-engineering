use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{CreateThread, PermissionMode, RunState};
use orbyn_harness::{HostPort, StepReceiptKey, StepReceiptState, ToolOutcome, ToolProposal};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::coding::{CodingHostPort, CodingModePolicy, reconcile_prior_run};
use super::{ORBYN_HARNESS_ENGINE_ID, OrbynHarnessConfig, OrbynHarnessDriver};
use crate::agents::driver::harness::edit_host::sha256_hex;
use crate::agents::driver::harness::receipts::StepReceiptCoordinator;
use crate::agents::driver::harness::verify_cmd::{
    ApprovedVerificationProfile, HostConfinementCapability,
};
use crate::agents::driver::{EngineDriver, RunKind, RunSpec};
use crate::app::{Core, CoreConfig};
use crate::store::{Admission, Store};
use crate::testing::{TempDir, library};

pub(super) fn sample_spec(checkout: PathBuf, thread_id: &str, run_id: &str) -> RunSpec {
    RunSpec {
        run_id: run_id.to_owned(),
        thread_id: thread_id.to_owned(),
        cwd: checkout.clone(),
        checkout,
        library: PathBuf::new(),
        local_skills: None,
        prompt: "edit".into(),
        user_prompt: "edit".into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode: PermissionMode::Supervised,
        model: None,
        effort: None,
        options: BTreeMap::new(),
        resume: None,
        mcp_url: None,
        server_url: None,
        run_dir: PathBuf::new(),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
    }
}

fn seed_dispatched_and_resume(
    core: &Core,
    thread_id: &str,
    run1_id: &str,
    call_id: &str,
    tool: &str,
    args: &serde_json::Value,
    target_rev: Option<String>,
) -> String {
    let coord = StepReceiptCoordinator::new(Arc::clone(&core.store));
    let key = StepReceiptKey {
        run_id: run1_id.into(),
        step_index: 0,
        call_id: call_id.into(),
    };
    let intent = coord
        .persist_intent(key.clone(), tool, args, 1, target_rev)
        .expect("intent");
    coord
        .mark_dispatched(&key, &intent.request_digest)
        .expect("dispatched");
    core.store
        .finish_run(run1_id, RunState::Failed, Some("crashed"))
        .expect("close run1");
    core.store
        .admit_run(Admission {
            thread_id,
            prompt: "resume",
            actor: "t",
        })
        .expect("run2")
        .id
}

fn sample_profile() -> ApprovedVerificationProfile {
    ApprovedVerificationProfile {
        profile_id: "check-true".into(),
        executable: "git".into(),
        args: vec!["--version".into()],
        timeout_ms: 5_000,
        max_output_bytes: 16 * 1024,
    }
}

async fn setup_fixture() -> (TempDir, Core, String, String, String, PathBuf) {
    let dir = TempDir::new();
    let root = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.harness_beta = true;
    let core = Core::open(config).expect("core opens");
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .expect("workspace setup");

    let project = core
        .new_project("coding-unit-proj", false, None)
        .await
        .expect("project");
    core.store.trust_project(&project.id, "t").expect("trust");
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: ORBYN_HARNESS_ENGINE_ID.into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            branch_name_seed: None,
            effort: None,
            options: BTreeMap::new(),
        })
        .await
        .expect("thread");
    let checkout = PathBuf::from(&thread.cwd);
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "test",
            actor: "t",
        })
        .expect("admit run");
    (dir, core, project.id, thread.id, run.id, checkout)
}

#[test]
fn coding_mode_is_disabled_by_default() {
    let dir = TempDir::new();
    let cfg = OrbynHarnessConfig::new("http://127.0.0.1:8080/v1/chat/completions", "local-m");
    assert!(!cfg.coding_enabled);
    assert!(cfg.verification_profiles.is_empty());

    let store = Arc::new(Store::open(&dir.path().join("db.sqlite3"), "test-epoch").expect("store"));
    let driver = OrbynHarnessDriver::new(cfg, store).expect("driver");
    assert!(!driver.coding_enabled());
    assert_eq!(driver.descriptor().name, "Orbyn Harness (Read-only)");
    assert!(!driver.descriptor().capabilities.approvals);
}

#[test]
fn policy_double_gates_advertisement_on_coding_mode_tools_and_confinement() {
    let spec = sample_spec(PathBuf::from("/tmp/repo"), "t1", "r1");
    let profiles = vec![sample_profile()];
    let supported = HostConfinementCapability::Supported {
        backend: "test".into(),
    };
    let unsupported = HostConfinementCapability::Unsupported {
        reason: "no sandbox".into(),
    };

    // 1. Coding disabled -> only read_file when tools_permitted.
    let ro = CodingModePolicy::evaluate(false, &spec, &profiles, supported.clone());
    assert!(!ro.edit_enabled && !ro.verify_enabled);
    let ro_names: Vec<String> = ro
        .advertised_tools(true, &profiles)
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(ro_names, vec!["read_file"]);

    // 2. Coding enabled + tools NOT permitted -> zero tools!
    let enabled = CodingModePolicy::evaluate(true, &spec, &profiles, supported.clone());
    assert!(enabled.advertised_tools(false, &profiles).is_empty());

    // 3. Coding enabled + tools permitted + supported confinement -> read_file, edit_file, run_verification.
    let all_names: Vec<String> = enabled
        .advertised_tools(true, &profiles)
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(
        all_names,
        vec!["read_file", "edit_file", "run_verification"]
    );

    // 4. Coding enabled + unsupported confinement -> edit_file only, no run_verification.
    let no_confine = CodingModePolicy::evaluate(true, &spec, &profiles, unsupported);
    let names: Vec<String> = no_confine
        .advertised_tools(true, &profiles)
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, vec!["read_file", "edit_file"]);

    // 5. Explicit read_only option disables coding even when driver_coding_enabled == true.
    let mut ro_spec = spec;
    ro_spec.options.insert("read_only".into(), "1".into());
    let forced_ro = CodingModePolicy::evaluate(true, &ro_spec, &profiles, supported);
    assert!(!forced_ro.is_coding_active());
}

#[tokio::test]
async fn dispatch_rejects_unadvertised_edit_and_verify_when_disabled() {
    let (_dir, core, project_id, thread_id, run_id, checkout) = setup_fixture().await;
    let file = checkout.join("hello.txt");
    std::fs::write(&file, "before\n").expect("write");

    let spec = sample_spec(checkout.clone(), &thread_id, &run_id);
    let policy = CodingModePolicy::evaluate(
        false,
        &spec,
        &[sample_profile()],
        HostConfinementCapability::Supported {
            backend: "test".into(),
        },
    );
    let (events_tx, _events_rx) = mpsc::channel(8);
    let host = CodingHostPort::new(
        Arc::clone(&core.store),
        project_id,
        run_id,
        thread_id,
        checkout,
        policy,
        vec![sample_profile()],
        None,
        events_tx,
        Default::default(),
    );

    let edit_outcome = host
        .execute_tool(
            ToolProposal {
                call_id: "c-edit".into(),
                name: "edit_file".into(),
                arguments: json!({
                    "path": "hello.txt",
                    "expected_revision": sha256_hex(b"before\n"),
                    "old_text": "before",
                    "new_text": "after",
                }),
            },
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(edit_outcome, ToolOutcome::Denied { .. }));
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "before\n");

    let verify_outcome = host
        .execute_tool(
            ToolProposal {
                call_id: "c-verify".into(),
                name: "run_verification".into(),
                arguments: json!({ "profile_id": "check-true" }),
            },
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(verify_outcome, ToolOutcome::Denied { .. }));
}

#[tokio::test]
async fn reconcile_prior_run_transitions_dispatched_to_unknown_and_blocks_replay() {
    let (_dir, core, project_id, thread_id, run1_id, checkout) = setup_fixture().await;
    let file = checkout.join("hello.txt");
    std::fs::write(&file, "before\n").expect("write");

    let rev = sha256_hex(b"before\n");
    let edit_args = json!({
        "path": "hello.txt", "expected_revision": rev, "old_text": "before", "new_text": "after",
    });
    let run2_id = seed_dispatched_and_resume(
        &core,
        &thread_id,
        &run1_id,
        "call_edit_1",
        "edit_file",
        &edit_args,
        Some(rev),
    );
    let prior = reconcile_prior_run(&core.store, &thread_id, &run2_id).unwrap();
    assert!(
        prior
            .context_notice
            .as_deref()
            .is_some_and(|n| n.contains("state=unknown"))
    );
    let run1_receipts = StepReceiptCoordinator::new(Arc::clone(&core.store))
        .list_receipts(&run1_id)
        .expect("receipts");
    assert_eq!(run1_receipts.len(), 1);
    assert_eq!(run1_receipts[0].state, StepReceiptState::Unknown);

    let spec2 = sample_spec(checkout.clone(), &thread_id, &run2_id);
    let policy = CodingModePolicy::evaluate(
        true,
        &spec2,
        &[],
        HostConfinementCapability::Supported {
            backend: "test".into(),
        },
    );
    let (events_tx, _events_rx) = mpsc::channel(8);
    let host = CodingHostPort::new(
        Arc::clone(&core.store),
        project_id,
        run2_id,
        thread_id,
        checkout,
        policy,
        Vec::new(),
        None,
        events_tx,
        prior,
    );
    let replay_outcome = host
        .execute_tool(
            ToolProposal {
                call_id: "call_edit_2".into(),
                name: "edit_file".into(),
                arguments: edit_args,
            },
            CancellationToken::new(),
        )
        .await;
    match replay_outcome {
        ToolOutcome::Failed { reason } => assert!(reason.contains("Unknown"), "{reason}"),
        other => panic!("expected Failed(Unknown) replay block, got {other:?}"),
    }
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "before\n");
}

#[tokio::test]
async fn reconcile_prior_run_blocks_unknown_verify_command_replay() {
    let (_dir, core, project_id, thread_id, run1_id, checkout) = setup_fixture().await;
    let profile = sample_profile();
    let verify_args = json!({
        "profile_id": profile.profile_id, "executable": profile.executable, "args": profile.args,
    });
    let run2_id = seed_dispatched_and_resume(
        &core,
        &thread_id,
        &run1_id,
        "call_verify_1",
        "verify_command",
        &verify_args,
        None,
    );
    let prior = reconcile_prior_run(&core.store, &thread_id, &run2_id).unwrap();
    assert!(
        prior
            .context_notice
            .as_deref()
            .is_some_and(|n| n.contains("verify_command"))
    );

    let spec2 = sample_spec(checkout.clone(), &thread_id, &run2_id);
    let policy = CodingModePolicy::evaluate(
        true,
        &spec2,
        std::slice::from_ref(&profile),
        HostConfinementCapability::Supported {
            backend: "test".into(),
        },
    );
    let (events_tx, _events_rx) = mpsc::channel(8);
    let host = CodingHostPort::new(
        Arc::clone(&core.store),
        project_id,
        run2_id,
        thread_id,
        checkout,
        policy,
        vec![profile],
        None,
        events_tx,
        prior,
    );
    let outcome = host
        .execute_tool(
            ToolProposal {
                call_id: "call_verify_2".into(),
                name: "run_verification".into(),
                arguments: json!({ "profile_id": "check-true" }),
            },
            CancellationToken::new(),
        )
        .await;
    match outcome {
        ToolOutcome::Failed { reason } => assert!(reason.contains("Unknown"), "{reason}"),
        other => panic!("expected Failed(Unknown) verify replay block, got {other:?}"),
    }
}

#[test]
fn reconcile_prior_run_propagates_receipt_store_errors() {
    use crate::store::{NewProject, NewThread};

    let dir = TempDir::new();
    let db_path = dir.path().join("orbyn.sqlite3");
    let store = Arc::new(Store::open(&db_path, "epoch-1").expect("open store"));
    let project = store
        .add_project(NewProject {
            path: dir.path().to_str().unwrap(),
            name: "p",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .expect("project");
    store.trust_project(&project.id, "t").expect("trust");
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: ORBYN_HARNESS_ENGINE_ID.into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .expect("thread");
    let run1 = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "first",
            actor: "t",
        })
        .expect("run1");
    store
        .finish_run(&run1.id, RunState::Completed, None)
        .expect("finish run1");
    let run2 = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "second",
            actor: "t",
        })
        .expect("run2");

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("DROP TABLE harness_step_receipts")
        .unwrap();

    let err = reconcile_prior_run(&store, &thread.id, &run2.id)
        .expect_err("reconcile_prior_run must propagate receipt store errors");
    assert!(
        matches!(err, crate::error::CoreError::Store(_)),
        "expected CoreError::Store, got {err:?}"
    );
}
