//! Runner digest pinning: the configured pin must match the capability probe.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{RunnerCapabilities, RunnerRequest, RunnerResponse};
use tokio::sync::watch;

use super::test_support::plain_core;
use super::{CounterexampleRunnerConfig, RunnerFailure, ScenarioRunner};
use crate::testing::TempDir;

struct PinRunner(&'static str);

#[async_trait]
impl ScenarioRunner for PinRunner {
    async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
        Ok(RunnerCapabilities {
            name: "pin-runner".into(),
            version: "1".into(),
            digest: self.0.into(),
            fixtures: Vec::new(),
            max_schedules: 1,
            budget_ms: 10_000,
            supports_variants: false,
        })
    }

    async fn run(
        &self,
        _request: &RunnerRequest,
        _timeout: Duration,
        _cancel: watch::Receiver<bool>,
    ) -> std::result::Result<RunnerResponse, RunnerFailure> {
        Err(RunnerFailure {
            reason: "unused".into(),
            timed_out: false,
        })
    }
}

#[tokio::test]
async fn runner_digest_pin_must_match_the_probed_runner() {
    let parsed = CounterexampleRunnerConfig::from_env_value(
        r#"{"program":"/bin/node","args":["runner.mjs"],"digest":" AABB "}"#,
    )
    .unwrap();
    assert_eq!(parsed.pinned_digest().as_deref(), Some("aabb"));
    let bare = CounterexampleRunnerConfig::from_env_value("/bin/node").unwrap();
    assert_eq!(bare.pinned_digest(), None);

    let dir = TempDir::new();
    let core = plain_core(&dir);
    let pinned = CounterexampleRunnerConfig {
        program: "unused-runner".into(),
        args: Vec::new(),
        cwd: None,
        digest: Some("  AABB ".into()),
    };
    core.crew.counterexamples.configure(Some(pinned));
    core.set_counterexample_runner_for_test(Some(Arc::new(PinRunner("aabb"))));
    let status = core.counterexample_runner_status().await;
    assert!(status.available, "{:?}", status.reason);
    assert_eq!(status.capabilities.unwrap().digest, "aabb");
    core.set_counterexample_runner_for_test(Some(Arc::new(PinRunner("ccdd"))));
    let status = core.counterexample_runner_status().await;
    assert!(!status.available);
    assert!(
        status
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("pinned runner digest")),
        "{status:?}"
    );
    core.crew
        .counterexamples
        .configure(Some(CounterexampleRunnerConfig {
            program: "unused-runner".into(),
            args: Vec::new(),
            cwd: None,
            digest: None,
        }));
    core.set_counterexample_runner_for_test(Some(Arc::new(PinRunner("ccdd"))));
    assert!(core.counterexample_runner_status().await.available);
    core.runs.shutdown().await;
}
