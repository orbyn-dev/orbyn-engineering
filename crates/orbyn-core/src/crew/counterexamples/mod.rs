//! Counterexamples: executable engineering memory and bounded counterexample discovery.
//!
//! A scenario is a small declarative record over a code-owned fixture. The core validates it,
//! generates a bounded set of schedules, hands each schedule to an explicitly configured and
//! capability-verified runner, judges the observed frames, shrinks a failure and persists the
//! evidence. It never executes scenario text or repository instructions, never treats a
//! simulation as a passing browser test, and never lets a stale, cancelled or interrupted run
//! become a pass. Futures stays synthetic and separate.

mod automation;
pub(crate) use automation::proof::{isolated_repair, repair_verifier};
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
pub mod immunity;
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
pub(in crate::crew) mod test_support;
#[cfg(test)]
mod tests;
mod tools;

pub use finding::{MAX_FAILED_REPAIRS, finding_digest, finding_from_run, finding_summary};
pub use runner::{CounterexampleRunnerConfig, ProcessRunner, RunnerFailure, ScenarioRunner};
pub use scenario::{
    CounterexampleCreateOutcome, fixture_digest, fixture_name, fixture_version, normalize_spec,
    scenario_digest,
};
pub use tools::{COUNTEREXAMPLE_DISPATCH_TOOL, COUNTEREXAMPLE_DRAFT_TOOL};
pub(crate) use tools::{is_tool, tool_specs};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbyn_contracts::{
    CounterexampleProject, CounterexampleRetentionReport, CounterexampleRetentionRequest,
    CounterexampleRunnerStatus, RunnerCapabilities,
};

use crate::app::Core;
use crate::error::Result;

/// How long a verified capability list is reused. A runner restart or update is re-probed after this.
const CAPABILITIES_TTL: Duration = Duration::from_secs(30);

/// Runner, pinned digest and monotonic generation updated together so an in-flight capability
/// probe always compares against its own pinned digest and never overwrites a newer runner's cache.
#[derive(Default)]
struct RunnerSlot {
    runner: Option<Arc<dyn ScenarioRunner>>,
    pinned_digest: Option<String>,
    generation: u64,
}

/// Cached capability probe tagged with the runner generation it was observed for.
struct CachedCapabilities {
    generation: u64,
    at: Instant,
    result: std::result::Result<RunnerCapabilities, String>,
}

/// Counterexamples runtime state: the approved runner, cached capabilities and per-run cancellation.
pub(crate) struct CounterexamplesRuntime {
    slot: Mutex<RunnerSlot>,
    cancels: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    immunity_cancels: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    capabilities: Mutex<Option<CachedCapabilities>>,
    immunity_evaluator: Mutex<Option<Arc<dyn immunity::ImmunityTargetEvaluator>>>,
    /// Serialises one repair dispatch per core so two calls cannot both pass the unlinked check.
    repair_dispatch: tokio::sync::Mutex<()>,
    /// Serialises independent gate verification for one comparison at a time.
    gate_verify: tokio::sync::Mutex<()>,
}

impl Default for CounterexamplesRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for CounterexamplesRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CounterexamplesRuntime")
            .field(
                "runner",
                &self
                    .slot
                    .lock()
                    .map(|s| s.runner.is_some())
                    .unwrap_or(false),
            )
            .finish()
    }
}

impl CounterexamplesRuntime {
    /// Initializes Counterexamples runtime state with the default production Bug Immunity evaluator.
    pub(crate) fn new() -> Self {
        Self {
            slot: Mutex::new(RunnerSlot::default()),
            cancels: Mutex::new(HashMap::new()),
            immunity_cancels: Mutex::new(HashMap::new()),
            capabilities: Mutex::new(None),
            immunity_evaluator: Mutex::new(Some(Arc::new(
                immunity::ProcessImmunityTargetEvaluator::new(),
            ))),
            repair_dispatch: tokio::sync::Mutex::new(()),
            gate_verify: tokio::sync::Mutex::new(()),
        }
    }

    /// Installs the person-configured runner. `None` leaves execution unavailable.
    pub(crate) fn configure(&self, config: Option<CounterexampleRunnerConfig>) {
        let pinned = config
            .as_ref()
            .and_then(CounterexampleRunnerConfig::pinned_digest);
        let runner =
            config.map(|config| Arc::new(ProcessRunner::new(config)) as Arc<dyn ScenarioRunner>);
        {
            let mut slot = self
                .slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slot.runner = runner;
            slot.pinned_digest = pinned;
            slot.generation = slot.generation.wrapping_add(1);
        }
        *self
            .capabilities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Holds the repair dispatch gate through the finding check, task queueing and task recording.
    pub(crate) async fn lock_repair_dispatch(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.repair_dispatch.lock().await
    }

    pub(crate) async fn lock_gate_verify(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.gate_verify.lock().await
    }

    pub(crate) fn runner(&self) -> Option<Arc<dyn ScenarioRunner>> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .runner
            .clone()
    }

    fn snapshot_runner(&self) -> (u64, Option<Arc<dyn ScenarioRunner>>, Option<String>) {
        let slot = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            slot.generation,
            slot.runner.clone(),
            slot.pinned_digest.clone(),
        )
    }

    fn generation(&self) -> u64 {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .generation
    }

    /// Test-only replacement; no production path can inject a runner after start.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_runner(&self, runner: Option<Arc<dyn ScenarioRunner>>) {
        {
            let mut slot = self
                .slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slot.runner = runner;
            slot.generation = slot.generation.wrapping_add(1);
        }
        *self
            .capabilities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    pub(crate) fn immunity_evaluator(&self) -> Option<Arc<dyn immunity::ImmunityTargetEvaluator>> {
        self.immunity_evaluator
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_immunity_evaluator(
        &self,
        evaluator: Option<Arc<dyn immunity::ImmunityTargetEvaluator>>,
    ) {
        *self
            .immunity_evaluator
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = evaluator;
    }

    pub(crate) fn register_immunity_cancel(
        &self,
        run_id: &str,
    ) -> Result<tokio::sync::watch::Receiver<bool>> {
        let mut cancels = self
            .immunity_cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match cancels.entry(run_id.to_owned()) {
            std::collections::hash_map::Entry::Occupied(_) => {
                Err(crate::error::CoreError::Invalid(format!(
                    "Bug Immunity evaluation '{run_id}' is already running."
                )))
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                let (sender, receiver) = tokio::sync::watch::channel(false);
                slot.insert(sender);
                Ok(receiver)
            }
        }
    }

    pub(crate) fn finish_immunity_cancel(&self, run_id: &str) {
        self.immunity_cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(run_id);
    }

    pub(crate) fn cancel_immunity(&self, run_id: &str) -> bool {
        let sender = self
            .immunity_cancels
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
        let (generation, Some(runner), pinned_digest) = self.crew.counterexamples.snapshot_runner()
        else {
            return CounterexampleRunnerStatus {
                available: false,
                capabilities: None,
                reason: Some("No Counterexamples runner is configured on this device.".into()),
            };
        };
        {
            let cache = self
                .crew
                .counterexamples
                .capabilities
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(cached) = cache.as_ref()
                && cached.generation == generation
                && cached.at.elapsed() < CAPABILITIES_TTL
            {
                return match &cached.result {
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
            Ok(capabilities) => match pinned_digest {
                Some(pinned) if !pinned.eq_ignore_ascii_case(&capabilities.digest) => Err(
                    "The Counterexamples runner does not match the pinned runner digest.".into(),
                ),
                _ => Ok(capabilities),
            },
            Err(failure) => Err(failure.reason),
        };
        {
            let mut cache = self
                .crew
                .counterexamples
                .capabilities
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.crew.counterexamples.generation() == generation {
                *cache = Some(CachedCapabilities {
                    generation,
                    at: Instant::now(),
                    result: result.clone(),
                });
            }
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

#[cfg(test)]
mod cache_race_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use orbyn_contracts::{RunnerCapabilities, RunnerRequest, RunnerResponse};
    use tokio::sync::{Notify, watch};

    use super::{RunnerFailure, ScenarioRunner};
    use crate::app::{Core, CoreConfig};

    struct GatedRunner {
        name: String,
        entered: Option<Arc<Notify>>,
        release: Option<Arc<Notify>>,
    }

    #[async_trait]
    impl ScenarioRunner for GatedRunner {
        async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
            if let Some(entered) = &self.entered {
                entered.notify_one();
            }
            if let Some(release) = &self.release {
                release.notified().await;
            }
            Ok(RunnerCapabilities {
                name: self.name.clone(),
                version: "1.0.0".into(),
                digest: "a".repeat(64),
                fixtures: Vec::new(),
                max_schedules: 4,
                budget_ms: 10_000,
                supports_variants: true,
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
    async fn stale_probe_does_not_overwrite_cache_after_runner_reconfigure() {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_preview = true;
        let core = Arc::new(Core::open(cfg).unwrap());

        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        core.set_counterexample_runner_for_test(Some(Arc::new(GatedRunner {
            name: "runner-a".into(),
            entered: Some(entered.clone()),
            release: Some(release.clone()),
        })));

        let probe_core = core.clone();
        let probe = tokio::spawn(async move { probe_core.counterexample_runner_status().await });
        entered.notified().await;

        // Swap to runner-b while runner-a's capability probe is in flight.
        core.set_counterexample_runner_for_test(Some(Arc::new(GatedRunner {
            name: "runner-b".into(),
            entered: None,
            release: None,
        })));
        release.notify_one();
        let first = probe.await.unwrap();
        assert_eq!(first.capabilities.unwrap().name, "runner-a");

        // Subsequent status read must observe runner-b, never runner-a's stale cached capabilities.
        let fresh = core.counterexample_runner_status().await;
        assert_eq!(fresh.capabilities.unwrap().name, "runner-b");
    }
}
