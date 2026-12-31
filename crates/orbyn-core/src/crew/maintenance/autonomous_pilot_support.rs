//! Deterministic test runner and PilotEnv harness for autonomous maintenance tests.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceJob, AutonomousMaintenanceMode,
    AutonomousTriggerOutcome, AutonomousTriggerRequest, AutonomousWorkflow, CounterexampleFinding,
    CounterexampleFixture, CounterexampleRun, CounterexampleScenario, RunStatus,
    RunnerCapabilities, RunnerRequest, RunnerResponse, ScenarioDraft, ScenarioRunStart,
    ScenarioStep, SetMaintenancePolicyRequest, WorkspaceSetup,
};
use serde_json::json;
use tokio::sync::watch;

use crate::agents::driver::{EngineDriver, EngineEvent, EngineOutcome, RunHandle, RunSpec};
use crate::app::{Core, CoreConfig};
use crate::crew::counterexamples::{RunnerFailure, ScenarioRunner, fixture_digest};
use crate::crew::fixtures;
use crate::error::Result;
use crate::testing::TempDir;

pub(super) struct PilotRunner {
    pub(super) pass: AtomicBool,
    pub(super) auto_fix: AtomicBool,
    pub(super) hold_cancel: AtomicBool,
    pub(super) fail_err: AtomicBool,
    pub(super) wrong_build: AtomicBool,
    pub(super) verification_calls: AtomicUsize,
    pub(super) hold_verification: AtomicBool,
    pub(super) verification_entered: tokio::sync::Notify,
    pub(super) verification_release: tokio::sync::Notify,
    checkout: std::sync::Mutex<Option<PathBuf>>,
}

impl PilotRunner {
    pub(super) fn start_worker(
        self: &Arc<Self>,
        spec: RunSpec,
        tx: tokio::sync::mpsc::Sender<EngineEvent>,
    ) -> RunHandle {
        let runner = self.clone();
        RunHandle {
            cancel: tokio_util::sync::CancellationToken::new(),
            input: None,
            control: None,
            task: tokio::spawn(async move {
                if spec.prompt.contains("Commit only your repair") {
                    let dir = &spec.checkout;
                    assert!(
                        dir.join(".git").is_file(),
                        "repair must run in a linked worktree"
                    );
                    std::fs::create_dir_all(dir.join("crates")).unwrap();
                    std::fs::write(dir.join("crates/repair"), spec.run_id).unwrap();
                    run_git(dir, &["add", "crates/repair"]);
                    commit_empty(dir, "repair");
                    *runner.checkout.lock().unwrap() = Some(dir.clone());
                    runner
                        .pass
                        .store(runner.auto_fix.load(Ordering::SeqCst), Ordering::SeqCst);
                } else if spec.prompt.contains("Review repair commit") {
                    let checkout = runner
                        .checkout
                        .lock()
                        .unwrap()
                        .clone()
                        .expect("isolated repair");
                    let commit = run_git(&checkout, &["rev-parse", "HEAD"]);
                    assert!(
                        spec.prompt
                            .contains(&format!("Review repair commit {commit} "))
                    );
                    assert!(!run_git(&checkout, &["show", "HEAD:crates/repair"]).is_empty());
                    assert!(!spec.prompt.contains("IndependentReviewGate: review batch"));
                    use orbyn_contracts::AgUiEvent;
                    let message_id = crate::util::new_id();
                    for event in [
                        AgUiEvent::TextMessageStart { message_id: message_id.clone(), role:"assistant".into() },
                        AgUiEvent::TextMessageContent { message_id: message_id.clone(), delta: json!({
                            "commit":commit,"verdict":"pass","summary":"Read the proposed repair from the candidate commit."
                        }).to_string() },
                        AgUiEvent::TextMessageEnd { message_id },
                    ] { tx.send(EngineEvent::Agui(event)).await.unwrap(); }
                }
                let _ = tx
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            }),
        }
    }

    fn observed_tree(&self) -> serde_json::Value {
        let dir = self.checkout.lock().unwrap().clone().unwrap();
        let commit = if self.wrong_build.load(Ordering::SeqCst) {
            "0".repeat(40)
        } else {
            run_git(&dir, &["rev-parse", "HEAD"])
        };
        let tree = run_git(&dir, &["rev-parse", "HEAD^{tree}"]);
        json!({
            "clean": true, "workspace": dir, "commit": commit, "tree": tree,
            "treeDigest": "a".repeat(64), "binaryDigest": "b".repeat(64), "uiDigest": "c".repeat(64),
            "buildStamp": { "builder": "pilot", "tree": tree, "commit": commit, "treeDigest": "a".repeat(64) }
        })
    }
}

#[async_trait]
impl ScenarioRunner for PilotRunner {
    async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
        let f1 = fixture_digest(CounterexampleFixture::ReviewsSwitchIdentity);
        let f2 = fixture_digest(CounterexampleFixture::ReviewsSwitchIdentityFixture);
        Ok(serde_json::from_value(json!({
            "name": "pilot-runner", "version": "1", "digest": "pilot-digest",
            "maxSchedules": 2, "budgetMs": 120_000, "supportsVariants": true,
            "fixtures": [
                { "fixture": "reviewsSwitchIdentity", "version": "1", "digest": f1 },
                { "fixture": "reviewsSwitchIdentityFixture", "version": "1", "digest": f2 }
            ]
        }))
        .unwrap())
    }

    async fn run(
        &self,
        req: &RunnerRequest,
        _: Duration,
        mut cancel: watch::Receiver<bool>,
    ) -> std::result::Result<RunnerResponse, RunnerFailure> {
        if self.fail_err.load(Ordering::SeqCst) {
            return Err(RunnerFailure {
                reason: "simulated runner crash".into(),
                timed_out: false,
            });
        }
        if self.hold_cancel.load(Ordering::SeqCst) {
            while !*cancel.borrow() && cancel.changed().await.is_ok() {}
            return Err(RunnerFailure {
                reason: "cancelled".into(),
                timed_out: false,
            });
        }
        if req.variant.is_some() {
            self.verification_calls.fetch_add(1, Ordering::SeqCst);
        }
        if req.variant.is_some() && self.hold_verification.swap(false, Ordering::SeqCst) {
            self.verification_entered.notify_one();
            self.verification_release.notified().await;
        }
        let pass = self.pass.load(Ordering::SeqCst);
        let tgt = req
            .schedule
            .steps
            .iter()
            .rev()
            .find_map(|s| match s {
                ScenarioStep::Select { item } => Some(item.as_str()),
                _ => None,
            })
            .unwrap_or("new");
        let oth = if tgt == "old" { "new" } else { "old" };
        let (phase, body) = if pass {
            ("settled", tgt)
        } else {
            ("switching", oth)
        };
        Ok(serde_json::from_value(json!({
            "observedTree": req.variant.as_ref().map(|_| self.observed_tree()),
            "ok": true, "runner": { "name": "pilot-runner", "version": "1", "digest": "pilot-digest" },
            "fixture": req.fixture, "fixtureDigest": fixture_digest(req.fixture), "completed": true, "durationMs": 10,
            "samples": [
                { "seq": 0, "tMs": 0, "phase": "loading", "selected": tgt, "loading": true, "completed": false },
                { "seq": 1, "tMs": 16, "phase": phase, "selected": tgt, "detail": tgt, "body": body, "loading": false, "completed": pass }
            ]
        })).unwrap())
    }
}

pub(super) struct PilotEnv {
    pub(super) dir: TempDir,
    pub(super) project_dir: PathBuf,
    pub(super) head: String,
    pub(super) core: Arc<Core>,
    pub(super) project: String,
    pub(super) thread_id: String,
    pub(super) runner: Arc<PilotRunner>,
    mk_driver: fn(Arc<PilotRunner>) -> Arc<dyn EngineDriver>,
}

fn pilot_cfg(data_dir: &Path, watch: Option<Duration>) -> CoreConfig {
    let mut cfg = CoreConfig::new(data_dir.join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.engines.known_engine_ids = Some(Vec::new());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    cfg.dev_background_watch_interval = watch;
    cfg
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(dir);
    orbyn_host::child_env::for_tool(&mut cmd);
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn commit_empty(dir: &Path, msg: &str) -> String {
    run_git(
        dir,
        &[
            "-c",
            "user.name=Pilot",
            "-c",
            "user.email=pilot@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            msg,
        ],
    );
    run_git(dir, &["rev-parse", "HEAD"])
}

impl PilotEnv {
    pub(super) async fn open_with(
        pass: bool,
        auto_fix: bool,
        mk_driver: fn(Arc<PilotRunner>) -> Arc<dyn EngineDriver>,
    ) -> Self {
        Self::open_with_watch(pass, auto_fix, None, mk_driver).await
    }

    pub(super) async fn open_with_watch(
        pass: bool,
        auto_fix: bool,
        watch: Option<Duration>,
        mk_driver: fn(Arc<PilotRunner>) -> Arc<dyn EngineDriver>,
    ) -> Self {
        let dir = TempDir::new();
        let runner = Arc::new(PilotRunner {
            pass: AtomicBool::new(pass),
            auto_fix: AtomicBool::new(auto_fix),
            hold_cancel: AtomicBool::new(false),
            fail_err: AtomicBool::new(false),
            wrong_build: AtomicBool::new(false),
            verification_calls: AtomicUsize::new(0),
            hold_verification: AtomicBool::new(false),
            verification_entered: tokio::sync::Notify::new(),
            verification_release: tokio::sync::Notify::new(),
            checkout: std::sync::Mutex::new(None),
        });
        let core = Self::wire(dir.path(), watch, &runner, mk_driver);
        let path = dir.path().join("project");
        std::fs::create_dir_all(&path).unwrap();
        run_git(&path, &["init", "-q", "-b", "main"]);
        run_git(&path, &["config", "--local", "user.name", "Pilot"]);
        run_git(
            &path,
            &["config", "--local", "user.email", "pilot@example.invalid"],
        );
        let head = commit_empty(&path, "init");
        let project = fixtures::project(&core, &path.to_string_lossy(), "PilotProj", true);
        core.store.trust_project(&project.id, "test").unwrap();
        let thread = fixtures::thread(
            &core,
            fixtures::ThreadSeed::new(&project.id, "Chief", "alpha", &path.to_string_lossy()),
        );
        let bot = |id: &str, role: &str| json!({ "id": id, "name": id, "role": role, "worktree_isolated": role == "builder", "face_color": "#4F8EF7", "provider": "alpha", "model": "default" });
        let prof: orbyn_contracts::ProjectCrewProfile = serde_json::from_value(json!({
            "project_id": project.id, "state": "ready", "default_thread_mode": "team",
            "work_mode": "isolated", "roster": [bot("builder", "builder"), bot("reviewer", "reviewer")]
        })).unwrap();
        core.crew_save_project_profile(&project.id, prof)
            .await
            .unwrap();
        let lib = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(WorkspaceSetup {
                url: None,
                adopt_path: Some(lib.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        Self {
            dir,
            project_dir: path,
            head,
            core,
            project: project.id,
            thread_id: thread.id,
            runner,
            mk_driver,
        }
    }

    fn wire(
        data_dir: &Path,
        watch: Option<Duration>,
        runner: &Arc<PilotRunner>,
        mk_driver: fn(Arc<PilotRunner>) -> Arc<dyn EngineDriver>,
    ) -> Arc<Core> {
        let core = Arc::new(Core::open(pilot_cfg(data_dir, watch)).unwrap());
        core.engines.register(mk_driver(runner.clone()));
        core.runs.ensure_crew_bound(&core);
        core.set_counterexample_runner_for_test(Some(runner.clone()));
        core
    }

    pub(super) async fn reopen(self) -> Self {
        let Self {
            dir,
            project_dir,
            head,
            core,
            project,
            thread_id,
            runner,
            mk_driver,
        } = self;
        core.runs.shutdown().await;
        drop(core);
        let core = Self::wire(dir.path(), None, &runner, mk_driver);
        Self {
            dir,
            project_dir,
            head,
            core,
            project,
            thread_id,
            runner,
            mk_driver,
        }
    }

    pub(super) fn git_commit(&mut self, msg: &str) -> String {
        self.head = commit_empty(&self.project_dir, msg);
        self.head.clone()
    }

    pub(super) fn set_mode_budget(&self, mode: AutonomousMaintenanceMode, cost_cents: u32) {
        let mut req: SetMaintenancePolicyRequest = serde_json::from_value(json!({
            "mode": mode, "enabledWorkflows": ["counterexamples"], "allowedPaths": ["crates/"], "allowedTools": ["cargo_test"],
            "allowedRoles": ["builder", "reviewer"], "approvedRunnerDigest": "pilot-digest", "maxConcurrency": 3, "timeBudgetSecs": 600, "costBudgetCents": cost_cents
        })).unwrap();
        req.continuous_interval_secs =
            (mode == AutonomousMaintenanceMode::Continuous).then_some(60);
        self.core
            .set_autonomous_maintenance_policy(&self.project, req, "person")
            .unwrap();
    }

    pub(super) fn set_mode(&self, mode: AutonomousMaintenanceMode) {
        self.set_mode_budget(mode, 500);
    }

    pub(super) fn reg(&self, d: &str, f: &str) -> AutonomousTriggerOutcome {
        self.trig_at(&self.head, "reproducible_regression", d, Some(f))
    }

    pub(super) fn reg_at(&self, rev: &str, d: &str, f: &str) -> AutonomousTriggerOutcome {
        self.trig_at(rev, "reproducible_regression", d, Some(f))
    }

    pub(super) fn trig(
        &self,
        origin: &str,
        digest: &str,
        feat: Option<&str>,
    ) -> AutonomousTriggerOutcome {
        self.trig_at(&self.head, origin, digest, feat)
    }

    pub(super) fn trig_at(
        &self,
        rev: &str,
        origin: &str,
        digest: &str,
        feat: Option<&str>,
    ) -> AutonomousTriggerOutcome {
        let (parent, bucket) = match origin {
            "repair_outcome" | "verifier_outcome" => (feat.map(str::to_owned), None),
            "scheduled_revalidation" => (None, Some("2026-12-29T10:00Z".into())),
            _ => (None, None),
        };
        let req = AutonomousTriggerRequest {
            workflow: AutonomousWorkflow::Counterexamples,
            source_revision: rev.into(),
            trigger_origin: origin.into(),
            trigger_evidence_digest: digest.into(),
            feature_key: feat.map(str::to_owned),
            parent_job_key: parent,
            schedule_bucket: bucket,
        };
        self.core
            .trigger_autonomous_maintenance(&self.project, req, None)
            .unwrap()
    }

    pub(super) fn mark_running(&self, key: &str, ext: bool, receipt_confirmed: bool) {
        self.core
            .store
            .update_maintenance_job_state(
                &self.project,
                key,
                AutonomousJobStatus::Running,
                ext,
                receipt_confirmed,
                1,
                2,
                "running",
                None,
                "2026-12-29T00:00:00Z",
            )
            .unwrap();
    }

    pub(super) fn jobs(&self) -> Vec<AutonomousMaintenanceJob> {
        self.core
            .store
            .list_maintenance_jobs(&self.project)
            .unwrap()
    }

    pub(super) fn draft(&self, title: &str) -> CounterexampleScenario {
        let d: ScenarioDraft = serde_json::from_value(json!({ "title": title, "spec": { "fixture": "reviewsSwitchIdentity", "items": [{"key":"old","label":"#41","title":"One"},{"key":"new","label":"#42","title":"Two"}], "rule": "identity", "steps": [{"kind":"open"},{"kind":"select","item":"old"},{"kind":"select","item":"new"}], "cache": "cold" } })).unwrap();
        self.core
            .crew_counterexample_create(&self.project, d, false)
            .unwrap()
    }

    pub(super) async fn start_provisional(
        &self,
        s: &CounterexampleScenario,
    ) -> Result<CounterexampleRun> {
        let body = ScenarioRunStart {
            digest: s.digest.clone(),
            thread_id: Some(self.thread_id.clone()),
        };
        self.core
            .crew_counterexample_start_provisional(&self.project, &s.id, body)
            .await
    }

    pub(super) async fn wait_run(&self, id: &str) -> CounterexampleRun {
        let get = || {
            self.core
                .crew_counterexample_run(&self.project, id)
                .unwrap()
        };
        wait_until(
            || !matches!(get().status, RunStatus::Running | RunStatus::Proposed),
            "run",
        )
        .await;
        get()
    }

    pub(super) async fn wait_finding(&self, run_id: &str) -> CounterexampleFinding {
        let get = || {
            self.core
                .store
                .counterexample_finding_for_run(&self.project, run_id)
                .unwrap()
        };
        wait_until(|| get().is_some(), "finding").await;
        get().unwrap()
    }
}

pub(super) async fn wait_until(mut check: impl FnMut() -> bool, what: &str) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !check() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}
