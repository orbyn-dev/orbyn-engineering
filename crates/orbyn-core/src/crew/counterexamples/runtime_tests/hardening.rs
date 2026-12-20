use std::sync::atomic::{AtomicU32, Ordering};

use async_trait::async_trait;
use orbyn_contracts::{RunnerSchedule, ScenarioRule, ScenarioStep};
use tokio::sync::watch;

use super::*;

struct RepeatErrorRunner {
    calls: AtomicU32,
}

impl RepeatErrorRunner {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicU32::new(0),
        })
    }

    fn identity(&self) -> RunnerIdentity {
        RunnerIdentity {
            name: "repeat-error-runner".into(),
            version: "1".into(),
            digest: "repeat-error-digest".into(),
        }
    }
}

const LEAK: &str = "sk-abcdefghijklmnopqrstuvwxyz1234567890";

#[async_trait]
impl ScenarioRunner for RepeatErrorRunner {
    async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
        Ok(RunnerCapabilities {
            name: "repeat-error-runner".into(),
            version: "1".into(),
            digest: "repeat-error-digest".into(),
            fixtures: vec![RunnerFixture {
                fixture: CounterexampleFixture::ReviewsSwitchIdentity,
                version: "1".into(),
                digest: fixture_digest(CounterexampleFixture::ReviewsSwitchIdentity).into(),
            }],
            max_schedules: 1,
            budget_ms: 120_000,
            supports_variants: false,
        })
    }

    async fn run(
        &self,
        request: &RunnerRequest,
        _timeout: Duration,
        _cancel: watch::Receiver<bool>,
    ) -> std::result::Result<RunnerResponse, RunnerFailure> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 {
            return Ok(RunnerResponse {
                ok: true,
                runner: self.identity(),
                fixture: request.fixture,
                fixture_digest: fixture_digest(request.fixture).into(),
                error: None,
                completed: true,
                samples: samples(request, true),
                duration_ms: 10,
                observed_tree: None,
            });
        }
        Err(RunnerFailure {
            reason: format!("runner stderr: raw prose {LEAK}\nsecond raw line"),
            timed_out: false,
        })
    }
}

#[tokio::test]
async fn repeat_errors_pass_through_the_runner_redactor_and_never_persist_a_secret() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(RepeatErrorRunner::new()));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Inconclusive);
    let error = run.error.unwrap_or_default();
    assert!(!error.contains(LEAK), "{error}");
    assert!(!error.contains('\n'), "{error}");
    assert!(error.chars().count() <= 240, "{}", error.chars().count());
    let view =
        serde_json::to_string(&core.crew_counterexample_project(&project).await.unwrap()).unwrap();
    assert!(!view.contains(LEAK), "{view}");
}

#[test]
fn slow_runner_fixture_parks_until_killed() {
    let Ok(root) = std::env::var("ORBYN_COUNTEREXAMPLE_TEMP_ROOT") else {
        return;
    };
    let capture = std::env::temp_dir().join("orbyn-counterexample-temp-capture.txt");
    let _ = std::fs::write(capture, root);
    std::thread::park();
}

#[tokio::test]
async fn a_timed_out_runner_is_killed_and_its_core_owned_temp_root_is_removed() {
    let exe = std::env::current_exe().unwrap();
    let runner = crate::crew::counterexamples::ProcessRunner::new(
        crate::crew::counterexamples::CounterexampleRunnerConfig {
            program: exe.to_string_lossy().into_owned(),
            args: vec![
                "--exact".into(),
                "crew::counterexamples::runtime_tests::hardening::slow_runner_fixture_parks_until_killed".into(),
                "--nocapture".into(),
            ],
            cwd: None,
            digest: None,
        },
    );
    let capture = std::env::temp_dir().join("orbyn-counterexample-temp-capture.txt");
    let _ = std::fs::remove_file(&capture);
    let request = RunnerRequest {
        fixture: CounterexampleFixture::ReviewsSwitchIdentity,
        items: vec![],
        rule: ScenarioRule::Identity,
        schedule: RunnerSchedule {
            id: 1,
            label: "baseline".into(),
            steps: vec![ScenarioStep::Open],
            cache: ScenarioCache::Cold,
            replies: vec![],
            seed: 1,
        },
        timeout_ms: 500,
        variant: None,
    };
    let (_tx, rx) = watch::channel(false);
    let error = runner
        .run(&request, Duration::from_secs(2), rx)
        .await
        .unwrap_err();
    assert!(error.timed_out, "{}", error.reason);
    let root = std::fs::read_to_string(&capture).expect("the wrapper reported its temp root");
    let _ = std::fs::remove_file(&capture);
    assert!(!std::path::Path::new(root.trim()).exists(), "{root}");
}

#[tokio::test]
async fn checkout_revision_fails_closed_on_git_errors() {
    let dir = TempDir::new();
    let core = open(dir.path());
    let folder = dir.path().join("not-a-repo");
    std::fs::create_dir_all(&folder).unwrap();
    let project = fixtures::project(&core, &folder.to_string_lossy(), "Git", true);
    core.store.trust_project(&project.id, "test").unwrap();
    let error = core
        .scenario_revision(&project.id, None)
        .await
        .expect_err("a git read error must fail closed");
    assert!(matches!(error, CoreError::Git(_)), "{error:?}");
    let plain_path = dir.path().join("plain");
    let plain = fixtures::project(&core, &plain_path.to_string_lossy(), "Plain", false);
    assert_eq!(
        core.scenario_revision(&plain.id, None).await.unwrap(),
        "runner"
    );
}

#[tokio::test]
async fn the_blocking_checkout_revision_matches_the_async_one_and_fails_closed() {
    let dir = TempDir::new();
    let core = open(dir.path());
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let mut command = std::process::Command::new("git");
        command.arg("-C").arg(&repo).args(args);
        orbyn_host::child_env::for_tool(&mut command);
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    git(&["init", "-q"]);
    std::fs::write(repo.join("README.md"), "base\n").unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Counterexamples Test",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-qm",
        "base",
    ]);
    let head = git(&["rev-parse", "HEAD"]);
    let project = fixtures::project(&core, &repo.to_string_lossy(), "Git", true);
    core.store.trust_project(&project.id, "test").unwrap();
    assert_eq!(head.len(), 40);
    assert_eq!(
        core.scenario_revision(&project.id, None).await.unwrap(),
        head
    );
    assert_eq!(
        core.scenario_revision_blocking(&project.id, None).unwrap(),
        head
    );

    let broken = dir.path().join("not-a-repo");
    std::fs::create_dir_all(&broken).unwrap();
    let broken_project = fixtures::project(&core, &broken.to_string_lossy(), "Broken", true);
    core.store
        .trust_project(&broken_project.id, "test")
        .unwrap();
    assert!(matches!(
        core.scenario_revision_blocking(&broken_project.id, None),
        Err(CoreError::Git(_))
    ));

    let plain_path = dir.path().join("plain");
    let plain = fixtures::project(&core, &plain_path.to_string_lossy(), "Plain", false);
    assert_eq!(
        core.scenario_revision_blocking(&plain.id, None).unwrap(),
        "runner"
    );
}
