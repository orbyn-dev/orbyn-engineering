use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use orbyn_store::{Admission, NewProject, NewThread, Store};
use orbyn_util::testing::TempDir;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::{
    ApprovalDecision, ApprovedVerificationProfile, CommandApprovalDecision, CommandApprovalGate,
    EditApprovalGate, EditGrantBinding, EditGrantToken, sha256_hex,
};

pub(super) struct QualFixture {
    _dir: TempDir,
    pub(super) db_path: PathBuf,
    pub(super) checkout: PathBuf,
    pub(super) data_dir: PathBuf,
    pub(super) store: Arc<Store>,
    pub(super) project_id: String,
    pub(super) thread_id: String,
    pub(super) run_id: String,
}

impl QualFixture {
    pub(super) fn new(initial_source: &str) -> Self {
        let dir = TempDir::new();
        let checkout = dir.path().join("checkout");
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(checkout.join("src")).expect("src dir");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        std::fs::write(checkout.join("src/calc.rs"), initial_source).expect("write calc.rs");

        let db_path = data_dir.join("orbyn.sqlite3");
        let store = Arc::new(Store::open(&db_path, "qual-epoch-1").expect("open store"));
        let project = store
            .add_project(NewProject {
                path: checkout.to_string_lossy().as_ref(),
                name: "qual-project",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .expect("add project");
        store.trust_project(&project.id, "tester").expect("trust");
        let thread = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "qual-thread".into(),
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
                prompt: "fix add() in src/calc.rs",
                actor: "tester",
            })
            .expect("admit run");
        store.mark_starting(&run.id).expect("starting");
        store.mark_running(&run.id).expect("running");

        Self {
            _dir: dir,
            db_path,
            checkout,
            data_dir,
            store,
            project_id: project.id,
            thread_id: thread.id,
            run_id: run.id,
        }
    }

    pub(super) fn calc_bytes(&self) -> Vec<u8> {
        std::fs::read(self.checkout.join("src/calc.rs")).expect("read calc.rs")
    }

    pub(super) fn calc_rev(&self) -> String {
        sha256_hex(&self.calc_bytes())
    }
}

pub(super) struct StaticEditGate {
    approve: bool,
    pub(super) calls: AtomicUsize,
}

impl StaticEditGate {
    pub(super) fn allow() -> Arc<Self> {
        Arc::new(Self {
            approve: true,
            calls: AtomicUsize::new(0),
        })
    }

    pub(super) fn deny() -> Arc<Self> {
        Arc::new(Self {
            approve: false,
            calls: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl EditApprovalGate for StaticEditGate {
    async fn request_approval(
        &self,
        binding: &EditGrantBinding,
        _unified_diff: &str,
        _cancel: CancellationToken,
    ) -> ApprovalDecision {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.approve {
            ApprovalDecision::Approved(EditGrantToken::for_binding(
                format!("qual-grant-{n}"),
                binding,
            ))
        } else {
            ApprovalDecision::Denied("operator denied patch".into())
        }
    }
}

pub(super) struct CountingCmdGate {
    pub(super) calls: AtomicUsize,
}

impl CountingCmdGate {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl CommandApprovalGate for CountingCmdGate {
    async fn approve_command(
        &self,
        _run_id: &str,
        _profile_id: &str,
        _checkout: &Path,
        _cancel: CancellationToken,
    ) -> CommandApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        CommandApprovalDecision::Approved
    }
}

fn py_exe() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

pub(super) fn verify_calc_profile() -> ApprovedVerificationProfile {
    ApprovedVerificationProfile {
        profile_id: "check-calc".into(),
        executable: py_exe().into(),
        args: vec![
            "-c".into(),
            "import pathlib; txt = pathlib.Path('src/calc.rs').read_text(); \
             assert 'a + b' in txt, txt; print('VERIFIED_OK')"
                .into(),
        ],
        timeout_ms: 10_000,
        max_output_bytes: 8_192,
    }
}
