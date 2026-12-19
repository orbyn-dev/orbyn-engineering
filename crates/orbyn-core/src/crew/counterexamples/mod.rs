//! Counterexamples: executable engineering memory and bounded counterexample discovery.
//!
//! A scenario is a small declarative record over a code-owned fixture. The core validates it,
//! generates a bounded set of schedules, hands each schedule to an explicitly configured and
//! capability-verified runner, judges the observed frames, shrinks a failure and persists the
//! evidence. It never executes scenario text or repository instructions, never treats a
//! simulation as a passing browser test, and never lets a stale, cancelled or interrupted run
//! become a pass. Futures stays synthetic and separate.

mod automation;
#[cfg(test)]
#[path = "automation/tests.rs"]
mod automation_tests;
#[cfg(test)]
#[path = "automation/verification_tests.rs"]
mod automation_verification_tests;
mod comparison;
mod context;
#[cfg(test)]
mod context_tests;
#[cfg(test)]
mod draft_tool_tests;
mod finding;
#[cfg(test)]
mod hardening_tests;
#[cfg(test)]
#[path = "automation/p6_budget_tests.rs"]
mod p6_budget_tests;
pub mod reality;
#[cfg(test)]
mod repair_tests;
pub mod runner;
#[cfg(test)]
mod runner_pin_tests;
mod runtime;
#[cfg(test)]
mod runtime_tests;
mod samples;
mod scenario;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
mod tools;

pub use finding::{MAX_FAILED_REPAIRS, finding_digest, finding_from_run, finding_summary};
pub use runner::{CounterexampleRunnerConfig, ProcessRunner, RunnerFailure, ScenarioRunner};
pub use scenario::{
    fixture_digest, fixture_name, fixture_version, normalize_spec, scenario_digest,
};
pub use tools::{COUNTEREXAMPLE_DISPATCH_TOOL, COUNTEREXAMPLE_DRAFT_TOOL};
pub(crate) use tools::{is_tool, tool_specs};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbyn_contracts::{
    CounterexampleFinding, CounterexampleProject, CounterexampleRetentionReport,
    CounterexampleRetentionRequest, CounterexampleRun, CounterexampleRunReport,
    CounterexampleRunnerStatus, CounterexampleScenario, RunnerCapabilities,
};

use crate::app::Core;
use crate::error::Result;

/// How long a verified capability list is reused. A runner restart or update is re-probed after this.
const CAPABILITIES_TTL: Duration = Duration::from_secs(30);

impl Core {
    /// Proposes a counterexample finding for a finished run without writing to storage.
    pub fn propose_counterexample_finding(
        &self,
        scenario: &CounterexampleScenario,
        run: &CounterexampleRun,
        report: &CounterexampleRunReport,
    ) -> Option<CounterexampleFinding> {
        finding_from_run(scenario, run, report)
    }
}

/// Counterexamples runtime state: the approved runner, cached capabilities and per-run cancellation.
#[derive(Default)]
pub(crate) struct CounterexamplesRuntime {
    runner: Mutex<Option<Arc<dyn ScenarioRunner>>>,
    pinned_digest: Mutex<Option<String>>,
    cancels: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    capabilities: tokio::sync::Mutex<Option<(Instant, Result<RunnerCapabilities, String>)>>,
    /// Serialises one repair dispatch per core so two calls cannot both pass the unlinked check.
    repair_dispatch: tokio::sync::Mutex<()>,
    /// Serialises independent gate verification for one comparison at a time.
    gate_verify: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for CounterexamplesRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CounterexamplesRuntime")
            .field(
                "runner",
                &self.runner.lock().map(|r| r.is_some()).unwrap_or(false),
            )
            .finish()
    }
}

impl CounterexamplesRuntime {
    /// Installs the person-configured runner. `None` leaves execution unavailable.
    pub(crate) fn configure(&self, config: Option<CounterexampleRunnerConfig>) {
        let pinned = config
            .as_ref()
            .and_then(CounterexampleRunnerConfig::pinned_digest);
        let runner =
            config.map(|config| Arc::new(ProcessRunner::new(config)) as Arc<dyn ScenarioRunner>);
        *self
            .runner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = runner;
        *self
            .pinned_digest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = pinned;
        if let Ok(mut cache) = self.capabilities.try_lock() {
            *cache = None;
        }
    }

    /// Holds the repair dispatch gate through the finding check, task queueing and task recording.
    pub(crate) async fn lock_repair_dispatch(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.repair_dispatch.lock().await
    }

    pub(crate) async fn lock_gate_verify(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.gate_verify.lock().await
    }

    pub(crate) fn runner(&self) -> Option<Arc<dyn ScenarioRunner>> {
        self.runner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn pinned_digest(&self) -> Option<String> {
        self.pinned_digest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Test-only replacement; no production path can inject a runner after start.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_runner(&self, runner: Option<Arc<dyn ScenarioRunner>>) {
        *self
            .runner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = runner;
        if let Ok(mut cache) = self.capabilities.try_lock() {
            *cache = None;
        }
    }

    pub(crate) fn register_cancel(&self, run_id: &str) -> tokio::sync::watch::Receiver<bool> {
        let (sender, receiver) = tokio::sync::watch::channel(false);
        self.cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(run_id.to_owned(), sender);
        receiver
    }

    pub(crate) fn finish_cancel(&self, run_id: &str) {
        self.cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(run_id);
    }

    /// Signals the runner process for one run to stop. A run with no live task is left to the
    /// database transition, which the finishing task rechecks before it writes a result.
    pub(crate) fn cancel(&self, run_id: &str) -> bool {
        let sender = self
            .cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .cloned();
        match sender {
            Some(sender) => {
                let _ = sender.send(true);
                true
            }
            None => false,
        }
    }
}

impl Core {
    /// Verifies the configured runner's capability list, reusing a fresh probe.
    pub(crate) async fn counterexample_runner_status(&self) -> CounterexampleRunnerStatus {
        let Some(runner) = self.crew.counterexamples.runner() else {
            return CounterexampleRunnerStatus {
                available: false,
                capabilities: None,
                reason: Some("No Counterexamples runner is configured on this device.".into()),
            };
        };
        {
            let cache = self.crew.counterexamples.capabilities.lock().await;
            if let Some((at, result)) = cache.as_ref()
                && at.elapsed() < CAPABILITIES_TTL
            {
                return match result {
                    Ok(capabilities) => CounterexampleRunnerStatus {
                        available: true,
                        capabilities: Some(capabilities.clone()),
                        reason: None,
                    },
                    Err(reason) => CounterexampleRunnerStatus {
                        available: false,
                        capabilities: None,
                        reason: Some(reason.clone()),
                    },
                };
            }
        }
        let result = match runner.capabilities().await {
            Ok(capabilities) => match self.crew.counterexamples.pinned_digest() {
                Some(pinned) if !pinned.eq_ignore_ascii_case(&capabilities.digest) => Err(
                    "The Counterexamples runner does not match the pinned runner digest.".into(),
                ),
                _ => Ok(capabilities),
            },
            Err(failure) => Err(failure.reason),
        };
        {
            let mut cache = self.crew.counterexamples.capabilities.lock().await;
            *cache = Some((Instant::now(), result.clone()));
        }
        match result {
            Ok(capabilities) => CounterexampleRunnerStatus {
                available: true,
                capabilities: Some(capabilities),
                reason: None,
            },
            Err(reason) => CounterexampleRunnerStatus {
                available: false,
                capabilities: None,
                reason: Some(reason),
            },
        }
    }

    /// The project's Counterexamples view: runner availability, scenario versions, runs and
    /// findings. Reads are local; every mutation is a Person route or an internal Crew call.
    pub async fn crew_counterexample_project(
        &self,
        project: &str,
    ) -> Result<CounterexampleProject> {
        self.counterexample_access(project)?;
        let runner = self.counterexample_runner_status().await;
        Ok(CounterexampleProject {
            enabled: true,
            runner,
            scenarios: self.store.counterexample_scenarios(project)?,
            runs: self.store.counterexample_runs(project)?,
            findings: self.store.counterexample_findings(project)?,
            comparisons: self
                .comparison_views(self.store.counterexample_comparisons(project)?)
                .await,
        })
    }

    /// A person trims the bounded Counterexamples tables to explicit per-list caps. Only the
    /// oldest terminal rows are removed; a dry run reports counts without deleting or auditing.
    pub fn crew_counterexample_retention(
        &self,
        project: &str,
        request: CounterexampleRetentionRequest,
    ) -> Result<CounterexampleRetentionReport> {
        self.counterexample_access(project)?;
        self.store.counterexample_retention(project, &request)
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Test-only runner injection, for deterministic core and route tests.
    pub fn set_counterexample_runner_for_test(&self, runner: Option<Arc<dyn ScenarioRunner>>) {
        self.crew.counterexamples.set_runner(runner);
    }
}
