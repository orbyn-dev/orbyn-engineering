//! One readiness record per executable, profile, account and host, shared by Crew setup
//! and every chat picker. The builder is pure: it reads an engine status and the model
//! list a discovery probe already returned. It never starts a run or sends a prompt, so
//! background readiness never spends paid model traffic.

use std::collections::HashMap;

use orbyn_contracts::{
    AuthState, CompatibilityStatus, EngineCapabilities, EngineControlMatrix, EngineModels,
    EngineStartIssueKind, EngineStatus, EngineTier, ProviderReadiness, ReadinessAction,
    ReadinessEvidence, ReadinessRoleCapabilities, ReadinessRuntime, ReadinessStage,
    ReadinessStageStatus, ReadinessStep, RuntimeSource,
};

use crate::agents::engines::known::known_engine;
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

fn actions_for(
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

fn record_key(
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
    let installed_ready =
        stage_status(&stages, ReadinessStep::RuntimeInstalled) == ReadinessStageStatus::Ready;
    stages.push(if !installed_ready {
        not_checked(ReadinessStep::RuntimeReachable)
    } else if let Some(problem) = problem {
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
    let authenticated_ready =
        stage_status(&stages, ReadinessStep::Authenticated) == ReadinessStageStatus::Ready;
    stages.push(if !authenticated_ready {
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
    let connection: Option<String> = None;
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
        self.in_flight.remove(engine);
        next
    }

    /// A probe ended without a record (cancelled, timed out, or failed before building one).
    pub fn abandon_probe(&mut self, engine: &str) {
        self.in_flight.remove(engine);
    }

    /// Publish a probe answer. A stale generation is discarded and reported as false.
    pub fn publish(&mut self, record: ProviderReadiness) -> bool {
        if record.generation != self.generation(&record.engine) {
            if self.in_flight.get(&record.engine) == Some(&record.generation) {
                self.in_flight.remove(&record.engine);
            }
            return false;
        }
        if self.in_flight.get(&record.engine) == Some(&record.generation) {
            self.in_flight.remove(&record.engine);
        }
        self.records.insert(record.engine.clone(), record);
        true
    }

    /// The shared record Crew setup and chat pickers both read.
    pub fn record(&self, engine: &str) -> Option<&ProviderReadiness> {
        self.records.get(engine)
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
    /// The capability matrix for the live registry plus the known engine catalog. Read-only;
    /// never starts a process or sends a prompt.
    pub async fn engine_capabilities(&self) -> Result<EngineControlMatrix> {
        let statuses = self.engines.statuses(false).await?;
        Ok(crate::agents::capabilities::capability_matrix(&statuses))
    }

    /// The shared readiness record for one engine. One probe is in flight per engine; a late
    /// probe for an older account generation is discarded by the ledger. Discovery uses the
    /// existing status and model list only, so it sends no prompt and no paid model traffic.
    pub async fn engine_readiness(&self, id: &str, refresh: bool) -> Result<ProviderReadiness> {
        self.engines.driver(id)?;
        let current = lock_ledger(&self.readiness).record(id).cloned();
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
            return self.build_readiness(id, refresh, generation).await;
        };
        match self.build_readiness(id, refresh, generation).await {
            Ok(record) => {
                lock_ledger(&self.readiness).publish(record.clone());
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
    ) -> Result<ProviderReadiness> {
        let status = self.engines.status(id).await?;
        let models = self.engine_models(id, refresh).await.ok();
        let started = session_started(&status, models.as_ref());
        let probed_at = crate::util::now();
        Ok(provider_readiness_with(
            &status,
            models.as_ref(),
            started,
            generation,
            "local",
            &probed_at,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{EngineTier, PermissionMode};
    use serde_json::json;

    fn status(change: serde_json::Value) -> EngineStatus {
        let base = json!({
            "id": "codex", "name": "Codex", "tier": "native",
            "capabilities": {
                "streaming": true, "approvals": true, "resume": true, "mcp": true,
                "sandbox": false, "managed": true, "skill_delivery": ["native_skill_root"],
                "steer": true, "fork": true, "revert": false,
                "permission_modes": PermissionMode::ALL,
            },
            "installed": true, "path": "/usr/local/bin/codex", "version": "0.166.0",
            "auth": "logged_in", "installer": "unknown", "latest": null,
            "support": "tested", "update_command": null, "manual_hint": null,
            "sign_in_command": null, "updating": false, "problem": null
        });
        let mut merged = base.as_object().unwrap().clone();
        if let Some(changes) = change.as_object() {
            for (key, value) in changes {
                merged.insert(key.clone(), value.clone());
            }
        }
        serde_json::from_value(serde_json::Value::Object(merged)).unwrap()
    }

    fn models(ids: &[&str]) -> EngineModels {
        serde_json::from_value(json!({
            "engine": "codex", "source": "engine",
            "models": ids.iter().map(|id| json!({ "id": id, "label": id, "description": null, "is_default": false, "custom": false, "options": [] })).collect::<Vec<_>>(),
            "error": null, "checked_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    fn step(record: &ProviderReadiness, wanted: ReadinessStep) -> &ReadinessStage {
        record
            .stages
            .iter()
            .find(|stage| stage.step == wanted)
            .unwrap()
    }

    #[test]
    fn all_stages_ready_when_the_engine_answers_probes() {
        let record = provider_readiness_with(
            &status(json!({})),
            Some(&models(&["gpt-5"])),
            Some(true),
            0,
            "local",
            "2026-12-16T00:00:00Z",
        );
        assert_eq!(record.first_failing_step, None);
        assert!(record.actions.is_empty());
        assert_eq!(record.evidence, ReadinessEvidence::Live);
        assert!(record.role_capabilities.follow_up);
        assert!(record.role_capabilities.steer);
        assert!(record.role_capabilities.stop);
        assert!(record.role_capabilities.resume);
        assert!(record.role_capabilities.skills);
        assert_eq!(record.runtime.source, RuntimeSource::External);
        assert!(record.key.starts_with("codex@local:external:0.166.0"));
        assert_eq!(record.stages.len(), 5);
    }

    #[test]
    fn missing_runtime_is_the_first_failure_and_offers_locate_only_for_external() {
        let missing = status(json!({ "installed": false, "problem": "not found on PATH" }));
        let codex = provider_readiness_with(&missing, None, None, 0, "local", "t");
        assert_eq!(
            codex.first_failing_step,
            Some(ReadinessStep::RuntimeInstalled)
        );
        assert_eq!(
            codex.actions,
            vec![ReadinessAction::LocateExecutable, ReadinessAction::Recheck]
        );
        assert_eq!(
            step(&codex, ReadinessStep::RuntimeInstalled)
                .detail
                .as_deref(),
            Some("not found on PATH")
        );
        assert_eq!(
            step(&codex, ReadinessStep::RuntimeReachable).status,
            ReadinessStageStatus::NotChecked
        );

        let bundled = status(json!({ "id": "deepseek", "name": "DeepSeek", "installed": false }));
        let deepseek = provider_readiness_with(&bundled, None, None, 0, "local", "t");
        assert_eq!(deepseek.runtime.source, RuntimeSource::Bundled);
        assert_eq!(
            deepseek.actions,
            vec![ReadinessAction::Repair, ReadinessAction::Recheck]
        );
        assert!(
            !deepseek
                .actions
                .contains(&ReadinessAction::LocateExecutable)
        );
    }

    #[test]
    fn auth_model_and_session_failures_name_the_first_step_and_its_actions() {
        let signed_out = status(json!({ "auth": "logged_out" }));
        let record = provider_readiness_with(
            &signed_out,
            Some(&models(&["gpt-5"])),
            Some(true),
            0,
            "local",
            "t",
        );
        assert_eq!(
            record.first_failing_step,
            Some(ReadinessStep::Authenticated)
        );
        assert_eq!(
            record.actions,
            vec![ReadinessAction::SignIn, ReadinessAction::Recheck]
        );
        assert_eq!(
            step(&record, ReadinessStep::ModelAvailable).status,
            ReadinessStageStatus::NotChecked
        );

        let unknown_auth = status(json!({ "auth": "unknown" }));
        let record = provider_readiness_with(
            &unknown_auth,
            Some(&models(&["gpt-5"])),
            None,
            0,
            "local",
            "t",
        );
        assert_eq!(
            record.first_failing_step,
            Some(ReadinessStep::Authenticated)
        );
        assert_eq!(
            step(&record, ReadinessStep::Authenticated).status,
            ReadinessStageStatus::Unknown
        );
        assert_eq!(
            record.actions,
            vec![ReadinessAction::SignIn, ReadinessAction::Recheck]
        );

        let no_models = status(json!({}));
        let empty = models(&[]);
        let record = provider_readiness_with(&no_models, Some(&empty), Some(true), 0, "local", "t");
        assert_eq!(
            record.first_failing_step,
            Some(ReadinessStep::ModelAvailable)
        );
        assert_eq!(
            record.actions,
            vec![ReadinessAction::RefreshModels, ReadinessAction::Recheck]
        );

        let failed_start = status(json!({
            "start_issue": { "kind": "failed", "message": "The agent refused to start.", "at": "2026-01-01T00:00:00Z" }
        }));
        let record = provider_readiness_with(
            &failed_start,
            Some(&models(&["gpt-5"])),
            Some(true),
            0,
            "local",
            "t",
        );
        assert_eq!(
            record.first_failing_step,
            Some(ReadinessStep::SessionStartable)
        );
        assert_eq!(record.actions, vec![ReadinessAction::Recheck]);
        assert_eq!(
            step(&record, ReadinessStep::SessionStartable).status,
            ReadinessStageStatus::Failed
        );
    }

    #[test]
    fn session_start_is_unknown_without_a_probe_and_never_claimed() {
        let record = provider_readiness_with(
            &status(json!({})),
            Some(&models(&["gpt-5"])),
            None,
            0,
            "local",
            "t",
        );
        assert_eq!(
            record.first_failing_step,
            Some(ReadinessStep::SessionStartable)
        );
        assert_eq!(
            step(&record, ReadinessStep::SessionStartable).status,
            ReadinessStageStatus::Unknown
        );

        let stand_in = status(json!({}));
        let mut fallback = models(&["gpt-5"]);
        fallback.fallback = true;
        fallback.error = Some("offline".into());
        let record =
            provider_readiness_with(&stand_in, Some(&fallback), Some(true), 0, "local", "t");
        assert_eq!(
            record.first_failing_step,
            Some(ReadinessStep::ModelAvailable)
        );
        assert_eq!(record.evidence, ReadinessEvidence::Cached);
        assert_eq!(
            step(&record, ReadinessStep::ModelAvailable).status,
            ReadinessStageStatus::Unknown
        );
    }

    #[test]
    fn one_probe_in_flight_and_late_account_answers_are_discarded() {
        let mut ledger = ReadinessLedger::default();
        assert_eq!(ledger.begin_probe("codex"), Some(0));
        assert_eq!(
            ledger.begin_probe("codex"),
            None,
            "a second view shares the in-flight probe"
        );
        let first = provider_readiness_with(
            &status(json!({})),
            Some(&models(&["gpt-5"])),
            Some(true),
            0,
            "local",
            "t1",
        );
        assert!(ledger.publish(first));
        assert!(!ledger.in_flight("codex"));
        assert_eq!(ledger.record("codex").unwrap().probed_at, "t1");

        let mut ledger = ReadinessLedger::default();
        assert_eq!(ledger.begin_probe("claude"), Some(0));
        let late = provider_readiness_with(
            &status(json!({ "id": "claude", "name": "Claude" })),
            Some(&models(&["m"])),
            Some(true),
            0,
            "local",
            "late",
        );
        assert_eq!(ledger.bump_generation("claude"), 1);
        assert!(
            !ledger.publish(late),
            "a late answer for the old account is discarded"
        );
        assert!(ledger.record("claude").is_none());
        assert!(
            !ledger.in_flight("claude"),
            "the old probe no longer holds the slot"
        );

        assert_eq!(ledger.begin_probe("claude"), Some(1));
        let current = provider_readiness_with(
            &status(json!({ "id": "claude", "name": "Claude" })),
            Some(&models(&["m"])),
            Some(true),
            1,
            "local",
            "current",
        );
        let old = provider_readiness_with(
            &status(json!({ "id": "claude", "name": "Claude" })),
            Some(&models(&["m"])),
            Some(true),
            0,
            "local",
            "old",
        );
        assert_ne!(current.key, old.key);
        assert!(ledger.publish(current));
        assert_eq!(ledger.record("claude").unwrap().generation, 1);
        assert_eq!(ledger.record("claude").unwrap().probed_at, "current");
    }

    #[test]
    fn role_capabilities_follow_declared_engine_facts() {
        let caps = EngineCapabilities {
            streaming: true,
            resume: false,
            steer: false,
            skill_delivery: Vec::new(),
            ..Default::default()
        };
        let roles = role_capabilities(&caps);
        assert!(roles.follow_up && roles.stop);
        assert!(!roles.steer && !roles.resume && !roles.skills);
    }

    #[test]
    fn engine_tier_is_read_from_the_status_contract() {
        assert_eq!(status(json!({})).tier, EngineTier::Native);
    }

    #[test]
    fn acp_session_probe_counts_as_session_startable_only_from_a_good_model_list() {
        let acp = status(json!({ "id": "gemini", "name": "Gemini", "tier": "acp" }));
        let good = models(&["m"]);
        assert_eq!(session_started(&acp, Some(&good)), Some(true));
        let mut fallback = models(&["m"]);
        fallback.fallback = true;
        assert_eq!(session_started(&acp, Some(&fallback)), None);
        let no_models = models(&[]);
        assert_eq!(session_started(&acp, Some(&no_models)), None);
        let native = status(json!({}));
        assert_eq!(session_started(&native, Some(&good)), None);
    }
}
