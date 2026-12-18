//! One readiness record per executable, profile, account and host, shared by Crew setup
//! and every chat picker. The builder is pure: it reads an engine status and the model
//! list a discovery probe already returned. It never starts a run or sends a prompt, so
//! background readiness never spends paid model traffic.

use std::collections::HashMap;

use orbyn_contracts::{
    AuthState, CompatibilityStatus, EngineCapabilities, EngineModels, EngineStartIssue,
    EngineStartIssueKind, EngineStatus, EngineTier, ProviderReadiness, ReadinessAction,
    ReadinessEvidence, ReadinessRoleCapabilities, ReadinessRuntime, ReadinessStage,
    ReadinessStageStatus, ReadinessStep, RuntimeSource,
};

use crate::agents::engines::known::known_engine;
pub use crate::agents::providers::adapter::{
    provider_readiness_with_registry, runtime_source_with_registry,
};
use crate::app::Core;
use crate::error::Result;

/// Where an engine runtime comes from. DeepSeek is bundled in the Orbyn package; every
/// other engine is an external program the person manages.
pub fn runtime_source(status: &EngineStatus) -> RuntimeSource {
    let family = status.instance_of.as_deref().unwrap_or(&status.id);
    if family == "deepseek" {
        RuntimeSource::Bundled
    } else if family == "fake" || family == "stand-in" {
        RuntimeSource::Unknown
    } else {
        RuntimeSource::External
    }
}

fn stage(
    step: ReadinessStep,
    status: ReadinessStageStatus,
    detail: Option<&str>,
) -> ReadinessStage {
    ReadinessStage {
        step,
        status,
        detail: detail.map(str::to_owned),
    }
}

fn ready(step: ReadinessStep) -> ReadinessStage {
    stage(step, ReadinessStageStatus::Ready, None)
}

fn not_checked(step: ReadinessStep) -> ReadinessStage {
    stage(step, ReadinessStageStatus::NotChecked, None)
}

fn stage_status(stages: &[ReadinessStage], step: ReadinessStep) -> ReadinessStageStatus {
    stages
        .iter()
        .find(|stage| stage.step == step)
        .map_or(ReadinessStageStatus::NotChecked, |stage| stage.status)
}

/// What a Crew role needs from the engine. Each capability follows an engine fact that
/// Orbyn already declares; nothing is assumed from a model list.
pub fn role_capabilities(capabilities: &EngineCapabilities) -> ReadinessRoleCapabilities {
    ReadinessRoleCapabilities {
        // A streaming run keeps the session open for a follow-up message.
        follow_up: capabilities.streaming,
        steer: capabilities.steer,
        // Every streaming driver has a stop path for its running turn.
        stop: capabilities.streaming,
        resume: capabilities.resume,
        skills: !capabilities.skill_delivery.is_empty(),
    }
}

pub(crate) fn actions_for(
    source: RuntimeSource,
    first: Option<ReadinessStep>,
    status: &EngineStatus,
) -> Vec<ReadinessAction> {
    let mut actions = Vec::new();
    let mut push = |action: ReadinessAction| {
        if !actions.contains(&action) {
            actions.push(action);
        }
    };
    match first {
        None => return actions,
        Some(ReadinessStep::RuntimeInstalled) | Some(ReadinessStep::RuntimeReachable) => {
            // Locate executable is only for external providers; a bundled runtime is repaired.
            match source {
                RuntimeSource::External => push(ReadinessAction::LocateExecutable),
                RuntimeSource::Bundled => push(ReadinessAction::Repair),
                RuntimeSource::Unknown => {}
            }
            push(ReadinessAction::Recheck);
        }
        Some(ReadinessStep::Authenticated) => {
            push(ReadinessAction::SignIn);
            push(ReadinessAction::Recheck);
        }
        Some(ReadinessStep::ModelAvailable) => {
            push(ReadinessAction::RefreshModels);
            push(ReadinessAction::Recheck);
        }
        Some(ReadinessStep::SessionStartable) => {
            if matches!(
                status.start_issue.as_ref().map(|issue| issue.kind),
                Some(EngineStartIssueKind::SignedOut)
            ) {
                push(ReadinessAction::SignIn);
            } else if source == RuntimeSource::Bundled {
                push(ReadinessAction::Repair);
            }
            push(ReadinessAction::Recheck);
        }
    }
    actions
}

pub(crate) fn record_key(
    engine: &str,
    runtime: &ReadinessRuntime,
    host: &str,
    profile: Option<&str>,
    connection: Option<&str>,
    generation: u64,
) -> String {
    let source = match runtime.source {
        RuntimeSource::Bundled => "bundled",
        RuntimeSource::External => "external",
        RuntimeSource::Unknown => "unknown",
    };
    let binary = runtime
        .version
        .as_deref()
        .or(runtime.path.as_deref())
        .unwrap_or("-");
    format!(
        "{engine}@{host}:{source}:{binary}:{}:{}:g{generation}",
        profile.unwrap_or("-"),
        connection.unwrap_or("-"),
    )
}

/// Build the shared readiness record from facts Orbyn already has. `session_started` is
/// the result of a real session probe: `Some(true)`/`Some(false)` when one ran, `None`
/// when none has, in which case the last stage stays Unknown rather than claimed ready.
pub fn provider_readiness_with(
    status: &EngineStatus,
    models: Option<&EngineModels>,
    session_started: Option<bool>,
    generation: u64,
    host: &str,
    probed_at: &str,
) -> ProviderReadiness {
    let source = runtime_source(status);
    let family = status.instance_of.as_deref().unwrap_or(&status.id);
    let problem = status
        .problem
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let not_found_detail = format!("{} was not found.", status.name);
    let mut stages = Vec::with_capacity(5);

    // 1. Runtime installed.
    stages.push(if status.installed {
        ready(ReadinessStep::RuntimeInstalled)
    } else {
        stage(
            ReadinessStep::RuntimeInstalled,
            ReadinessStageStatus::Failed,
            Some(problem.unwrap_or(not_found_detail.as_str())),
        )
    });

    // 2. Runtime reachable: a probe answered.
    // `EngineManager::with_start_issue` mirrors `start_issue.message` into `status.problem`
    // when no probe problem existed; that indicates a downstream auth or session issue, not an
    // unreachable runtime.
    let start_issue_mirrored_in_problem = status
        .start_issue
        .as_ref()
        .is_some_and(|issue| problem == Some(issue.message.trim()));
    let installed_ready =
        stage_status(&stages, ReadinessStep::RuntimeInstalled) == ReadinessStageStatus::Ready;
    stages.push(if !installed_ready {
        not_checked(ReadinessStep::RuntimeReachable)
    } else if let Some(problem) = problem
        && !start_issue_mirrored_in_problem
    {
        stage(
            ReadinessStep::RuntimeReachable,
            ReadinessStageStatus::Failed,
            Some(problem),
        )
    } else {
        ready(ReadinessStep::RuntimeReachable)
    });

    // 3. Authenticated.
    let runtime_ready =
        stage_status(&stages, ReadinessStep::RuntimeReachable) == ReadinessStageStatus::Ready;
    stages.push(if !runtime_ready {
        not_checked(ReadinessStep::Authenticated)
    } else if let Some(issue) = status
        .start_issue
        .as_ref()
        .filter(|issue| issue.kind == EngineStartIssueKind::SignedOut)
    {
        stage(
            ReadinessStep::Authenticated,
            ReadinessStageStatus::Failed,
            Some(issue.message.as_str()),
        )
    } else {
        let auth_detail = if known_engine(family).is_some() {
            "Sign-in could not be confirmed."
        } else {
            "Sign-in could not be confirmed for this engine."
        };
        match status.auth {
            AuthState::LoggedIn | AuthState::NotApplicable => ready(ReadinessStep::Authenticated),
            AuthState::LoggedOut => stage(
                ReadinessStep::Authenticated,
                ReadinessStageStatus::Failed,
                Some("The engine is signed out."),
            ),
            AuthState::Unknown => stage(
                ReadinessStep::Authenticated,
                ReadinessStageStatus::Unknown,
                Some(auth_detail),
            ),
        }
    });

    // 4. Model available. Discovery runs no prompt: it reads the model list only.
    // When sign-in status is Unknown (the CLI cannot confirm login without a live probe),
    // still evaluate live fetched models instead of forcing NotChecked.
    let auth_status = stage_status(&stages, ReadinessStep::Authenticated);
    let check_models = matches!(
        auth_status,
        ReadinessStageStatus::Ready | ReadinessStageStatus::Unknown
    );
    stages.push(if !check_models {
        not_checked(ReadinessStep::ModelAvailable)
    } else {
        match models {
            None => stage(
                ReadinessStep::ModelAvailable,
                ReadinessStageStatus::Unknown,
                Some("Models have not been read yet."),
            ),
            Some(models) if models.models.is_empty() => stage(
                ReadinessStep::ModelAvailable,
                ReadinessStageStatus::Failed,
                Some(
                    models
                        .error
                        .as_deref()
                        .unwrap_or("The engine reported no models."),
                ),
            ),
            Some(models) if models.fallback || models.error.is_some() => stage(
                ReadinessStep::ModelAvailable,
                ReadinessStageStatus::Unknown,
                Some(
                    models
                        .error
                        .as_deref()
                        .unwrap_or("The model list is a stand-in; it was not confirmed."),
                ),
            ),
            Some(_) => ready(ReadinessStep::ModelAvailable),
        }
    });

    // 5. Session startable. A previous start failure, a broken version or a failed
    // session probe is a real failure; with no probe evidence the stage stays Unknown.
    let models_ready =
        stage_status(&stages, ReadinessStep::ModelAvailable) == ReadinessStageStatus::Ready;
    stages.push(if !models_ready {
        not_checked(ReadinessStep::SessionStartable)
    } else if let Some(issue) = status.start_issue.as_ref() {
        stage(
            ReadinessStep::SessionStartable,
            ReadinessStageStatus::Failed,
            Some(issue.message.as_str()),
        )
    } else if let Some(compatibility) = status.compatibility.as_ref().filter(|compatibility| {
        matches!(
            compatibility.status,
            CompatibilityStatus::Broken | CompatibilityStatus::Unsupported
        )
    }) {
        stage(
            ReadinessStep::SessionStartable,
            ReadinessStageStatus::Failed,
            Some(compatibility.message.as_str()),
        )
    } else {
        match session_started {
            Some(true) => ready(ReadinessStep::SessionStartable),
            Some(false) => stage(
                ReadinessStep::SessionStartable,
                ReadinessStageStatus::Failed,
                Some("The last session start failed."),
            ),
            None => stage(
                ReadinessStep::SessionStartable,
                ReadinessStageStatus::Unknown,
                Some("No session has been started since the last probe."),
            ),
        }
    });

    let first_failing_step = stages
        .iter()
        .find(|stage| stage.status != ReadinessStageStatus::Ready)
        .map(|stage| stage.step);
    let runtime = ReadinessRuntime {
        source,
        path: status.path.clone(),
        version: status.version.clone(),
    };
    let profile = if status.instance_of.is_some() {
        Some(status.id.clone())
    } else {
        None
    };
    let account = status
        .account
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    let connection: Option<String> = if status.instance_of.is_some() {
        Some(status.id.clone())
    } else {
        None
    };
    let key = record_key(
        &status.id,
        &runtime,
        host,
        profile.as_deref(),
        connection.as_deref(),
        generation,
    );
    let evidence = match models {
        Some(models) if !models.fallback && models.error.is_none() => ReadinessEvidence::Live,
        Some(_) => ReadinessEvidence::Cached,
        None => ReadinessEvidence::Unverified,
    };
    // A good probe is a live answer with no failed stage and confirmed auth + models;
    // Unknown/NotChecked auth or model stages must not masquerade as a last-good check.
    let good = evidence == ReadinessEvidence::Live
        && stages
            .iter()
            .all(|stage| stage.status != ReadinessStageStatus::Failed)
        && stage_status(&stages, ReadinessStep::Authenticated) == ReadinessStageStatus::Ready
        && stage_status(&stages, ReadinessStep::ModelAvailable) == ReadinessStageStatus::Ready;
    let last_good_at = good.then(|| probed_at.to_owned());
    ProviderReadiness {
        engine: status.id.clone(),
        key,
        runtime,
        host: host.to_owned(),
        profile,
        account,
        connection,
        generation,
        probed_at: probed_at.to_owned(),
        last_good_at,
        role_capabilities: role_capabilities(&status.capabilities),
        actions: actions_for(source, first_failing_step, status),
        stages,
        first_failing_step,
        evidence,
    }
}

/// The readiness record for the local host, with a fresh timestamp.
pub fn provider_readiness(
    status: &EngineStatus,
    models: Option<&EngineModels>,
    session_started: Option<bool>,
    generation: u64,
) -> ProviderReadiness {
    let probed_at = crate::util::now();
    provider_readiness_with(
        status,
        models,
        session_started,
        generation,
        "local",
        &probed_at,
    )
}

/// The shared readiness ledger: one probe in flight per engine, and a late answer for an
/// older account generation is discarded instead of replacing the current record.
#[derive(Default)]
pub struct ReadinessLedger {
    generations: HashMap<String, u64>,
    in_flight: HashMap<String, u64>,
    records: HashMap<String, ProviderReadiness>,
    last_start_issues: HashMap<String, Option<EngineStartIssue>>,
}

impl ReadinessLedger {
    /// The current account/profile generation for an engine (0 before any change).
    pub fn generation(&self, engine: &str) -> u64 {
        self.generations.get(engine).copied().unwrap_or(0)
    }

    /// Start a probe when none is in flight; returns the generation the answer belongs to.
    /// A second caller shares the in-flight probe instead of starting another.
    pub fn begin_probe(&mut self, engine: &str) -> Option<u64> {
        if self.in_flight.contains_key(engine) {
            return None;
        }
        let generation = self.generation(engine);
        self.in_flight.insert(engine.to_owned(), generation);
        Some(generation)
    }

    /// The account or profile changed: later answers for the old generation are stale.
    pub fn bump_generation(&mut self, engine: &str) -> u64 {
        let next = self.generation(engine) + 1;
        self.generations.insert(engine.to_owned(), next);
        self.records.remove(engine);
        self.last_start_issues.remove(engine);
        self.in_flight.remove(engine);
        next
    }

    /// A probe ended without a record (cancelled, timed out, or failed before building one).
    pub fn abandon_probe(&mut self, engine: &str) {
        self.in_flight.remove(engine);
    }

    /// Publish a probe answer. A stale generation is discarded and reported as false. A failed
    /// answer keeps the previous record's `last_good_at` so a repair screen can still name the
    /// last good probe while showing the current failure.
    pub fn publish(&mut self, record: ProviderReadiness) -> bool {
        self.publish_with_issue(record, None)
    }

    /// Publish a probe answer together with the `start_issue` snapshot it was built from so
    /// subsequent non-refresh reads invalidate automatically when `start_issue` changes.
    pub(crate) fn publish_with_issue(
        &mut self,
        mut record: ProviderReadiness,
        issue: Option<EngineStartIssue>,
    ) -> bool {
        if record.generation != self.generation(&record.engine) {
            if self.in_flight.get(&record.engine) == Some(&record.generation) {
                self.in_flight.remove(&record.engine);
            }
            return false;
        }
        if self.in_flight.get(&record.engine) == Some(&record.generation) {
            self.in_flight.remove(&record.engine);
        }
        if record.last_good_at.is_none() {
            record.last_good_at = self
                .records
                .get(&record.engine)
                .and_then(|old| old.last_good_at.clone());
        }
        self.last_start_issues.insert(record.engine.clone(), issue);
        self.records.insert(record.engine.clone(), record);
        true
    }

    /// The shared record Crew setup and chat pickers both read.
    pub fn record(&self, engine: &str) -> Option<&ProviderReadiness> {
        self.records.get(engine)
    }

    /// Returns the cached record only if the engine's `start_issue` matches what was observed
    /// when the record was built.
    pub(crate) fn fresh_record(
        &self,
        engine: &str,
        current_issue: Option<&EngineStartIssue>,
    ) -> Option<&ProviderReadiness> {
        let record = self.records.get(engine)?;
        let recorded = self.last_start_issues.get(engine)?;
        if recorded.as_ref() == current_issue {
            Some(record)
        } else {
            None
        }
    }

    pub fn in_flight(&self, engine: &str) -> bool {
        self.in_flight.contains_key(engine)
    }
}

/// Whether the model discovery that just ran proves the runtime can start a session. ACP model
/// discovery opens a throwaway session in a temp folder with no prompt and closes it; a good
/// engine answer that listed models therefore confirms session start for an ACP agent. Other
/// families read models without starting a session, so they stay `None` (Unknown).
fn session_started(status: &EngineStatus, models: Option<&EngineModels>) -> Option<bool> {
    let listed = models.is_some_and(|models| {
        models.source == "engine"
            && !models.fallback
            && models.error.is_none()
            && !models.models.is_empty()
    });
    (status.tier == EngineTier::Acp && listed).then_some(true)
}

fn lock_ledger(
    mutex: &std::sync::Mutex<ReadinessLedger>,
) -> std::sync::MutexGuard<'_, ReadinessLedger> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Core {
    /// Drops any cached readiness record for `engine` and bumps its account/profile generation so
    /// the next readiness read re-probes and any in-flight answer from before the change is discarded.
    pub(crate) fn invalidate_readiness(&self, engine: &str) {
        lock_ledger(&self.readiness).bump_generation(engine);
    }

    /// The shared readiness record for one engine. One probe is in flight per engine; a late
    /// probe for an older account generation is discarded by the ledger. Discovery uses the
    /// existing status and model list only, so it sends no prompt and no paid model traffic.
    pub async fn engine_readiness(&self, id: &str, refresh: bool) -> Result<ProviderReadiness> {
        self.engines.driver(id)?;
        let current_issue = crate::agents::engines::start_issue::start_issue(id);
        let current = lock_ledger(&self.readiness)
            .fresh_record(id, current_issue.as_ref())
            .cloned();
        if !refresh && let Some(record) = current.as_ref() {
            return Ok(record.clone());
        }
        let generation = lock_ledger(&self.readiness).begin_probe(id);
        let Some(generation) = generation else {
            // A probe is already running for this engine. Return the shared record when one is
            // published; otherwise build from the same cached facts without starting a second
            // probe or publishing over the in-flight answer.
            if let Some(record) = current {
                return Ok(record);
            }
            let generation = lock_ledger(&self.readiness).generation(id);
            return self
                .build_readiness(id, refresh, generation)
                .await
                .map(|(record, _)| record);
        };
        match self.build_readiness(id, refresh, generation).await {
            Ok((record, issue)) => {
                lock_ledger(&self.readiness).publish_with_issue(record.clone(), issue);
                Ok(record)
            }
            Err(error) => {
                lock_ledger(&self.readiness).abandon_probe(id);
                Err(error)
            }
        }
    }

    async fn build_readiness(
        &self,
        id: &str,
        refresh: bool,
        generation: u64,
    ) -> Result<(ProviderReadiness, Option<EngineStartIssue>)> {
        let status = self.engines.status(id).await?;
        let models = self.engine_models(id, refresh).await.ok();
        let started = session_started(&status, models.as_ref());
        let probed_at = crate::util::now();
        let issue = status.start_issue.clone();
        Ok((
            provider_readiness_with_registry(
                &status,
                models.as_ref(),
                started,
                generation,
                "local",
                &probed_at,
                self.engines.provider_registry(),
            ),
            issue,
        ))
    }
}

#[cfg(test)]
#[path = "readiness_tests.rs"]
mod tests;
