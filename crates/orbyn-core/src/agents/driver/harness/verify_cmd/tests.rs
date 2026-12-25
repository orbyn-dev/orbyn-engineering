use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_harness::{ReconciliationAction, StepReceiptKey, StepReceiptState};
use orbyn_store::{Admission, NewProject, NewThread, Store};
use orbyn_util::testing::TempDir;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    ApprovedVerificationProfile, BoundedVerificationHost, CommandApprovalDecision,
    CommandApprovalGate, HostConfinementCapability, VERIFY_CAPABILITY_VERSION, VerificationOutcome,
    is_shell_executable, probe_verification_confinement,
    probe_verification_confinement_for_platform,
};
use crate::agents::driver::harness::receipts::StepReceiptCoordinator;

pub(super) fn py_exe() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

pub(super) fn py_profile(
    id: &str,
    code: &str,
    timeout_ms: u64,
    max_output_bytes: usize,
) -> ApprovedVerificationProfile {
    ApprovedVerificationProfile {
        profile_id: id.into(),
        executable: py_exe().into(),
        args: vec!["-c".into(), code.into()],
        timeout_ms,
        max_output_bytes,
    }
}

pub(super) struct Fixture {
    pub(super) _dir: TempDir,
    pub(super) store: Arc<Store>,
    pub(super) project_id: String,
    pub(super) thread_id: String,
    pub(super) run_id: String,
    pub(super) checkout: PathBuf,
    pub(super) data_dir: PathBuf,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let dir = TempDir::new();
        let checkout = dir.path().join("checkout");
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&checkout).expect("checkout dir");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        let store =
            Arc::new(Store::open(&data_dir.join("orbyn.sqlite3"), "epoch-1").expect("open"));
        let project = store
            .add_project(NewProject {
                path: checkout.to_string_lossy().as_ref(),
                name: "verify-cmd-project",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .expect("add project");
        store.trust_project(&project.id, "tester").expect("trust");
        let thread = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "verify-cmd".into(),
                engine: "codex".into(),
                model: None,
                cwd: checkout.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .expect("create thread");
        let run = store
            .admit_run(Admission {
                thread_id: &thread.id,
                prompt: "verify build",
                actor: "tester",
            })
            .expect("admit run");
        store.mark_starting(&run.id).expect("starting");
        store.mark_running(&run.id).expect("running");
        Self {
            _dir: dir,
            store,
            project_id: project.id,
            thread_id: thread.id,
            run_id: run.id,
            checkout,
            data_dir,
        }
    }

    pub(super) async fn run(
        &self,
        host: &BoundedVerificationHost,
        step: u32,
        call_id: &str,
        profile_id: &str,
    ) -> VerificationOutcome {
        host.run_verification(
            &self.run_id,
            &self.thread_id,
            &self.project_id,
            &self.checkout,
            step,
            call_id,
            profile_id,
            CancellationToken::new(),
        )
        .await
    }

    pub(super) fn receipts(&self) -> Vec<orbyn_harness::StepReceiptRecord> {
        StepReceiptCoordinator::new(Arc::clone(&self.store))
            .list_receipts(&self.run_id)
            .expect("list receipts")
    }

    pub(super) fn host(
        &self,
        gate: Arc<dyn CommandApprovalGate>,
        profiles: Vec<ApprovedVerificationProfile>,
    ) -> BoundedVerificationHost {
        BoundedVerificationHost::new(
            Arc::clone(&self.store),
            probe_verification_confinement(),
            gate,
        )
        .with_commands_enabled(true)
        .with_data_dir(self.data_dir.clone())
        .with_profiles(profiles)
    }
}

pub(super) struct ScriptedGate {
    decisions: Mutex<VecDeque<CommandApprovalDecision>>,
    calls: AtomicUsize,
}

impl ScriptedGate {
    pub(super) fn always_approve() -> Arc<Self> {
        Self::sequence(Vec::new())
    }

    pub(super) fn sequence(decisions: Vec<CommandApprovalDecision>) -> Arc<Self> {
        Arc::new(Self {
            decisions: Mutex::new(decisions.into()),
            calls: AtomicUsize::new(0),
        })
    }

    pub(super) fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl CommandApprovalGate for ScriptedGate {
    async fn approve_command(
        &self,
        _run_id: &str,
        _profile_id: &str,
        _checkout: &Path,
        cancel: CancellationToken,
    ) -> CommandApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if cancel.is_cancelled() {
            return CommandApprovalDecision::Cancelled;
        }
        self.decisions
            .lock()
            .expect("gate lock")
            .pop_front()
            .unwrap_or(CommandApprovalDecision::Approved)
    }
}

#[tokio::test]
async fn shell_and_wrapper_executables_relative_paths_and_unapproved_profiles_are_rejected() {
    let f = Fixture::new();
    let gate = ScriptedGate::always_approve();
    let forbidden = [
        "sh",
        "/bin/sh",
        "bash",
        "/usr/bin/zsh",
        "ash",
        "rbash",
        "mksh",
        "nu",
        "cmd",
        "cmd.exe",
        r"C:\Windows\System32\cmd.exe",
        "powershell",
        "powershell.exe",
        "pwsh",
        "pwsh.exe",
        "env",
        "/usr/bin/env",
        "busybox",
        "xargs",
    ];
    assert!(forbidden.iter().all(|s| is_shell_executable(s)));
    assert!(!is_shell_executable("cargo") && !is_shell_executable("python3"));

    let shell_profile = ApprovedVerificationProfile {
        profile_id: "bad-shell".into(),
        executable: "/bin/sh".into(),
        args: vec!["-c".into(), "echo should-not-run".into()],
        timeout_ms: 5_000,
        max_output_bytes: 1024,
    };
    let rel_profile = ApprovedVerificationProfile {
        profile_id: "bad-rel".into(),
        executable: "./scripts/verify".into(),
        args: Vec::new(),
        timeout_ms: 5_000,
        max_output_bytes: 1024,
    };
    assert!(rel_profile.validate().is_err());

    let host = BoundedVerificationHost::new(
        Arc::clone(&f.store),
        probe_verification_confinement_for_platform("macos"),
        gate.clone(),
    )
    .with_commands_enabled(true)
    .with_profiles([shell_profile, rel_profile]);

    let denied_shell = f.run(&host, 0, "call-shell", "bad-shell").await;
    assert!(
        matches!(denied_shell, VerificationOutcome::Denied { ref reason } if reason.contains("shell"))
    );
    let denied_rel = f.run(&host, 1, "call-rel", "bad-rel").await;
    assert!(
        matches!(denied_rel, VerificationOutcome::Denied { ref reason } if reason.contains("relative"))
    );
    let denied_unknown = f.run(&host, 2, "call-unknown", "does-not-exist").await;
    assert!(
        matches!(denied_unknown, VerificationOutcome::Denied { ref reason } if reason.contains("unapproved"))
    );
    assert_eq!(gate.calls(), 0);
}

#[tokio::test]
async fn unsupported_confinement_withholds_capability_and_denies_execution_across_platforms() {
    assert_eq!(
        probe_verification_confinement_for_platform("macos"),
        HostConfinementCapability::Supported {
            backend: "macos-sandbox-exec".into()
        }
    );
    assert_eq!(
        probe_verification_confinement_for_platform("linux"),
        HostConfinementCapability::Supported {
            backend: "linux-bwrap".into()
        }
    );
    assert!(matches!(
        probe_verification_confinement_for_platform("windows"),
        HostConfinementCapability::Unsupported { .. }
    ));
    assert!(matches!(
        probe_verification_confinement_for_platform("unsupported"),
        HostConfinementCapability::Unsupported { .. }
    ));

    let f = Fixture::new();
    let gate = ScriptedGate::always_approve();
    let profile = py_profile("ok", "print('ok')", 5_000, 512);

    let disabled_host = BoundedVerificationHost::new(
        Arc::clone(&f.store),
        probe_verification_confinement_for_platform("macos"),
        gate.clone(),
    )
    .with_profile(profile.clone());
    assert!(!disabled_host.is_capability_advertised());
    assert!(!disabled_host.advertise_command_execution());
    assert!(matches!(
        f.run(&disabled_host, 0, "call-disabled", "ok").await,
        VerificationOutcome::Denied { .. }
    ));

    let unsupported_host = BoundedVerificationHost::new(
        Arc::clone(&f.store),
        probe_verification_confinement_for_platform("unsupported"),
        gate.clone(),
    )
    .with_commands_enabled(true)
    .with_profile(profile.clone());
    assert!(!unsupported_host.is_capability_advertised());
    assert!(!unsupported_host.advertise_command_execution());
    let denied = f.run(&unsupported_host, 1, "call-unsup", "ok").await;
    assert!(
        matches!(denied, VerificationOutcome::Denied { ref reason } if reason.contains("confinement"))
    );
    assert_eq!(gate.calls(), 0);

    let enabled_host = BoundedVerificationHost::new(
        Arc::clone(&f.store),
        probe_verification_confinement_for_platform("macos"),
        gate,
    )
    .with_commands_enabled(true)
    .with_profile(profile);
    assert!(enabled_host.is_capability_advertised());
}

#[tokio::test]
async fn restart_during_execution_reconciles_to_unknown_and_does_not_rerun() {
    let f = Fixture::new();
    let gate = ScriptedGate::always_approve();
    let marker = f.checkout.join("must_not_exist.txt");
    let profile = py_profile(
        "side-effect-check",
        "open('must_not_exist.txt', 'w').write('ran')",
        5_000,
        512,
    );

    let coord = StepReceiptCoordinator::new(Arc::clone(&f.store));
    let key = StepReceiptKey {
        run_id: f.run_id.clone(),
        step_index: 0,
        call_id: "call-inflight".into(),
    };
    let args_json = json!({
        "profile_id": profile.profile_id,
        "executable": profile.executable,
        "args": profile.args,
    });
    let intent = coord
        .persist_intent(
            key.clone(),
            "verify_command",
            &args_json,
            VERIFY_CAPABILITY_VERSION,
            None,
        )
        .expect("persist intent");
    coord
        .mark_dispatched(&key, &intent.request_digest)
        .expect("mark dispatched");

    let actions = coord.reconcile_run(&f.run_id).expect("reconcile");
    assert!(matches!(
        actions.as_slice(),
        [ReconciliationAction::HoldUnknown(held)] if held.state == StepReceiptState::Unknown
    ));

    let host = BoundedVerificationHost::new(
        Arc::clone(&f.store),
        probe_verification_confinement_for_platform("macos"),
        gate.clone(),
    )
    .with_commands_enabled(true)
    .with_profile(profile);
    let outcome = f.run(&host, 0, "call-inflight", "side-effect-check").await;
    assert!(
        matches!(outcome, VerificationOutcome::Unknown { .. }),
        "got {outcome:?}"
    );
    assert_eq!(gate.calls(), 0);
    assert!(!marker.exists());
}

#[tokio::test]
async fn post_approval_cancellation_fails_closed_before_dispatch() {
    struct CancelOnApproveGate;
    #[async_trait]
    impl CommandApprovalGate for CancelOnApproveGate {
        async fn approve_command(
            &self,
            _run_id: &str,
            _profile_id: &str,
            _checkout: &Path,
            cancel: CancellationToken,
        ) -> CommandApprovalDecision {
            cancel.cancel();
            CommandApprovalDecision::Approved
        }
    }

    let f = Fixture::new();
    let marker = f.checkout.join("should_not_run.txt");
    let host = BoundedVerificationHost::new(
        Arc::clone(&f.store),
        probe_verification_confinement_for_platform("macos"),
        Arc::new(CancelOnApproveGate),
    )
    .with_commands_enabled(true)
    .with_profile(py_profile(
        "cancel-after-approve",
        "open('should_not_run.txt', 'w').write('ran')",
        5_000,
        512,
    ));

    let outcome = host
        .run_verification(
            &f.run_id,
            &f.thread_id,
            &f.project_id,
            &f.checkout,
            0,
            "call-post-cancel",
            "cancel-after-approve",
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(outcome, VerificationOutcome::Cancelled { .. }));
    assert!(!marker.exists());
    assert_eq!(f.receipts()[0].state, StepReceiptState::Denied);
}
