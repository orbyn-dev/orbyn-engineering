//! Opt-in built-in read-only `EngineDriver` backed by `orbyn-harness` and
//! single-admission native provider routing.

mod catalog;
mod coding;
#[cfg(test)]
mod coding_tests;
mod crew;
#[cfg(test)]
mod crew_tests;
mod crew_worker;
mod crew_worker_host;
mod media;
mod resolution;
pub(super) use resolution::validate_preference;
mod routing;
pub(crate) use resolution::{TurnPolicy, managed_turn};
pub(crate) use routing::{RoutedTransport, resolve_chat_profile};

pub use coding::{edit_file_tool_definition, run_verification_tool_definition};
pub use crew::{
    DELEGATE_CREW_TOOL_NAME, default_crew_delegation_policy, delegate_crew_tool_definition,
};

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{EngineCapabilities, EngineTier};
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, HarnessEvent, HostPort, ModelTransport,
    NoToolsHost, ProviderProfile, ProviderProtocol, ProviderValidationError, ToolDefinition,
    TurnLimits, TurnOutcome, VerificationState, is_loopback_route, normalize_and_validate_route,
    run_turn_with_host,
};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::connections::HarnessConnectionsManager;
use crate::agents::driver::harness::context_usage::to_thread_usage;
use crate::agents::driver::harness::credentials::{
    HarnessCredentialResolver, MemoryHarnessCredentialResolver,
};
use crate::agents::driver::harness::crew_delegation::CrewDelegationPolicy;
use crate::agents::driver::harness::host_port::ReadOnlyHostPort;
use crate::agents::driver::harness::verify_cmd::{
    ApprovedVerificationProfile, probe_verification_confinement,
};
use crate::agents::driver::harness::{map_harness_events, translate_run_spec};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::error::Result;
use crate::store::Store;

/// Engine identifier for the opt-in read-only Orbyn Harness beta driver.
pub const ORBYN_HARNESS_ENGINE_ID: &str = "orbyn-harness";

/// Runtime configuration for the opt-in read-only Orbyn Harness beta driver.
///
/// Disabled by default (`EngineConfig::harness_readonly_beta == None`).
#[derive(Clone, Debug, PartialEq)]
pub struct OrbynHarnessConfig {
    /// Trusted loopback OpenAI Chat Completions endpoint URL
    /// (for example `http://127.0.0.1:8080/v1/chat/completions`).
    pub endpoint_url: String,
    /// Model identifier sent to the local endpoint.
    pub model_id: String,
    /// Whether read-only tool calling (`read_file` only) is verified and enabled.
    pub tools_verified: bool,
    /// Explicit opt-in for governed coding mode (`edit_file` and predeclared `run_verification`).
    /// Defaults to `false` (read-only).
    pub coding_enabled: bool,
    /// Predeclared non-shell verification profiles enabled in coding mode.
    pub verification_profiles: Vec<ApprovedVerificationProfile>,
    /// Explicit opt-in policy for automatic lead-only Crew delegation (`delegate_crew`).
    /// Defaults to `None` (disabled).
    pub crew_delegation: Option<CrewDelegationPolicy>,
}

impl OrbynHarnessConfig {
    /// Creates a read-only beta config for a trusted local endpoint and model.
    pub fn new(endpoint_url: impl Into<String>, model_id: impl Into<String>) -> Self {
        Self {
            endpoint_url: endpoint_url.into(),
            model_id: model_id.into(),
            tools_verified: true,
            coding_enabled: false,
            verification_profiles: Vec::new(),
            crew_delegation: None,
        }
    }

    /// Sets whether the read-only `read_file` tool is enabled for this endpoint.
    pub fn with_tools_verified(mut self, tools_verified: bool) -> Self {
        self.tools_verified = tools_verified;
        self
    }

    /// Explicitly opts into governed coding mode (`edit_file` + `run_verification`).
    pub fn with_coding_enabled(mut self, coding_enabled: bool) -> Self {
        self.coding_enabled = coding_enabled;
        self
    }

    /// Attaches predeclared non-shell verification profiles for coding mode.
    pub fn with_verification_profiles(
        mut self,
        profiles: Vec<ApprovedVerificationProfile>,
    ) -> Self {
        self.verification_profiles = profiles;
        self
    }

    /// Explicitly opts into automatic lead-only Crew delegation (`delegate_crew`).
    pub fn with_crew_delegation(mut self, policy: Option<CrewDelegationPolicy>) -> Self {
        self.crew_delegation = policy;
        self
    }

    /// Validates the endpoint URL, loopback trust boundary, and model ID,
    /// returning the normalized [`ProviderProfile`] pinned for run admission.
    pub fn validate(&self) -> std::result::Result<ProviderProfile, ProviderValidationError> {
        let model_id = self.model_id.trim();
        if model_id.is_empty() || model_id.chars().any(char::is_control) {
            return Err(ProviderValidationError::EmptyModelId);
        }

        let normalized_route = normalize_and_validate_route(&self.endpoint_url, true)?;
        if !is_loopback_route(&normalized_route) {
            return Err(ProviderValidationError::UntrustedNoKeyAuth);
        }

        let (verification, capabilities) = if self.tools_verified {
            (
                VerificationState::ToolsVerified,
                CapabilitySnapshot {
                    declared_tools: true,
                    observed_tools: Some(true),
                    declared_streaming: true,
                    observed_streaming: Some(true),
                    max_context_tokens: None,
                    version: 1,
                },
            )
        } else {
            (
                VerificationState::TextVerified,
                CapabilitySnapshot {
                    declared_tools: false,
                    observed_tools: None,
                    declared_streaming: true,
                    observed_streaming: Some(true),
                    max_context_tokens: None,
                    version: 1,
                },
            )
        };

        let profile = ProviderProfile {
            profile_id: ORBYN_HARNESS_ENGINE_ID.to_owned(),
            revision: 1,
            name: "Orbyn Harness (Read-only)".to_owned(),
            protocol: ProviderProtocol::OpenAiChatCompletions,
            base_url: self.endpoint_url.trim().to_owned(),
            normalized_route,
            auth_mode: AuthMode::NoneLocalTrusted,
            credential_ref: None,
            model_id: model_id.to_owned(),
            capabilities,
            verification,
            explicit_local_trust: true,
            extra_headers: std::collections::BTreeMap::new(),
        };

        let _ = AdmittedProviderPlan::from_profile(
            &profile,
            model_id,
            usize::from(self.tools_verified),
        )?;
        Ok(profile)
    }
}

/// Returns the sole tool definition advertised by the read-only beta harness: `read_file`.
pub fn read_file_tool_definition() -> ToolDefinition {
    ToolDefinition {
        name: "read_file".into(),
        description: "Read a UTF-8 text file inside the project checkout (read-only).".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative path to the file inside the project checkout."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
    }
}

/// Opt-in built-in read-only `EngineDriver` running `orbyn-harness` over
/// configured provider profiles (`HarnessConnectionsManager`) or a validated
/// local loopback OpenAI Chat Completions fallback endpoint.
pub struct OrbynHarnessDriver {
    local_fallback: Option<(OrbynHarnessConfig, ProviderProfile)>,
    connections: Option<Arc<HarnessConnectionsManager>>,
    credentials: Arc<dyn HarnessCredentialResolver>,
    store: Arc<Store>,
    limits: TurnLimits,
    coding_enabled: bool,
    verification_profiles: Vec<ApprovedVerificationProfile>,
    crew_delegation: Option<CrewDelegationPolicy>,
}

impl OrbynHarnessDriver {
    /// Validates `config` and builds a read-only beta harness driver backed by
    /// a local loopback endpoint.
    pub fn new(
        config: OrbynHarnessConfig,
        store: Arc<Store>,
    ) -> std::result::Result<Self, ProviderValidationError> {
        let profile = config.validate()?;
        let coding_enabled = config.coding_enabled;
        let verification_profiles = config.verification_profiles.clone();
        let crew_delegation = config.crew_delegation.clone();
        Ok(Self {
            local_fallback: Some((config, profile)),
            connections: None,
            credentials: Arc::new(MemoryHarnessCredentialResolver::new()),
            store,
            limits: TurnLimits::default(),
            coding_enabled,
            verification_profiles,
            crew_delegation,
        })
    }

    /// Builds a harness driver wired to persistent provider profiles in
    /// `connections`, with an optional validated local loopback fallback.
    pub fn with_connections(
        store: Arc<Store>,
        connections: Arc<HarnessConnectionsManager>,
        credentials: Arc<dyn HarnessCredentialResolver>,
        local_fallback: Option<OrbynHarnessConfig>,
    ) -> std::result::Result<Self, ProviderValidationError> {
        let mut coding_enabled = false;
        let mut verification_profiles = Vec::new();
        let mut crew_delegation = None;
        let validated_local = match local_fallback {
            Some(cfg) => {
                let profile = cfg.validate()?;
                coding_enabled = cfg.coding_enabled;
                verification_profiles = cfg.verification_profiles.clone();
                crew_delegation = cfg.crew_delegation.clone();
                Some((cfg, profile))
            }
            None => None,
        };
        Ok(Self {
            local_fallback: validated_local,
            connections: Some(connections),
            credentials,
            store,
            limits: TurnLimits::default(),
            coding_enabled,
            verification_profiles,
            crew_delegation,
        })
    }

    /// Overrides the finite `TurnLimits` passed to `orbyn-harness::run_turn_with_host`.
    pub fn with_limits(mut self, limits: TurnLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Explicitly opts this driver into governed coding mode (default: `false`).
    pub fn with_coding_enabled(mut self, coding_enabled: bool) -> Self {
        self.coding_enabled = coding_enabled;
        self
    }

    /// Configures predeclared non-shell verification profiles for coding mode.
    pub fn with_verification_profiles(
        mut self,
        profiles: Vec<ApprovedVerificationProfile>,
    ) -> Self {
        self.verification_profiles = profiles;
        self
    }

    /// Configures opt-in lead-only Crew delegation policy (default: `None`).
    pub fn with_crew_delegation(mut self, policy: Option<CrewDelegationPolicy>) -> Self {
        self.crew_delegation = policy;
        self
    }

    /// Returns whether governed coding mode is explicitly enabled on this driver.
    pub fn coding_enabled(&self) -> bool {
        self.coding_enabled
    }

    /// Returns the configured Crew delegation policy, when enabled.
    pub fn crew_delegation(&self) -> Option<&CrewDelegationPolicy> {
        self.crew_delegation.as_ref()
    }

    /// Returns the validated local fallback configuration, when set.
    pub fn config(&self) -> Option<&OrbynHarnessConfig> {
        self.local_fallback.as_ref().map(|(cfg, _)| cfg)
    }
}

#[async_trait]
impl EngineDriver for OrbynHarnessDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: ORBYN_HARNESS_ENGINE_ID.into(),
            name: if self.coding_enabled {
                "Orbyn Harness".into()
            } else {
                "Orbyn Harness (Read-only)".into()
            },
            tier: EngineTier::Native,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: self.coding_enabled,
                managed: self.coding_enabled,
                permission_modes: if self.coding_enabled {
                    orbyn_contracts::PermissionMode::ALL.to_vec()
                } else {
                    Vec::new()
                },
                ..Default::default()
            },
        }
    }

    fn start_dir(&self, _root: &Path, checkout: &Path, _session: Option<&str>) -> Option<PathBuf> {
        Some(checkout.to_path_buf())
    }

    async fn probe(&self) -> EngineProbe {
        let (auth, problem) =
            catalog::probe_auth_state(self.connections.as_deref(), self.local_fallback.is_some());
        EngineProbe {
            path: Some(PathBuf::from("orbyn-harness")),
            version: Some(if self.coding_enabled {
                "native".into()
            } else {
                "read-only".into()
            }),
            auth: Some(auth),
            problem,
            ..EngineProbe::default()
        }
    }

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        Ok(Some(catalog::catalog_from_connections(
            self.connections.as_deref(),
            self.local_fallback.as_ref(),
        )))
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        let coding_policy = coding::CodingModePolicy::evaluate(
            self.coding_enabled,
            &spec,
            &self.verification_profiles,
            probe_verification_confinement(),
        );
        let crew_policy =
            crew::CrewModePolicy::evaluate(self.crew_delegation.as_ref(), &coding_policy, &spec);
        let admitted = routing::resolve_admitted_route(
            &spec,
            &self.store,
            self.connections.as_deref(),
            Arc::clone(&self.credentials),
            self.local_fallback.as_ref(),
            &coding_policy,
            &self.verification_profiles,
            crew_policy.is_enabled(),
        )?;

        let mut input = translate_run_spec(&spec, self.limits.clone());
        input.model = Some(admitted.plan.requested_model.clone());
        if !spec.attachments.is_empty() {
            if admitted.source != routing::RouteSource::ManagedProfile {
                media::check(&spec, None)?;
            }
            input.images = media::load(&self.store, &spec).await?;
        }

        let prior = coding::reconcile_prior_run(&self.store, &spec.thread_id, &spec.run_id)?;
        if let Some(notice) = prior.context_notice.as_deref() {
            if !input.context.is_empty() {
                input.context.push_str("\n\n");
            }
            input.context.push_str(notice);
        }

        let host: Arc<dyn HostPort> = if !admitted.plan.tools_permitted {
            Arc::new(NoToolsHost)
        } else {
            match self.store.thread(&spec.thread_id) {
                Ok(thread) if coding_policy.is_coding_active() => {
                    let data_dir = spec.confine.as_ref().map(|c| c.data.clone()).or_else(|| {
                        spec.run_dir
                            .parent()
                            .and_then(Path::parent)
                            .map(Path::to_path_buf)
                    });
                    let coding_host: Arc<dyn HostPort> = Arc::new(coding::CodingHostPort::new(
                        Arc::clone(&self.store),
                        thread.project_id.clone(),
                        spec.run_id.clone(),
                        spec.thread_id.clone(),
                        spec.checkout.clone(),
                        coding_policy.clone(),
                        self.verification_profiles.clone(),
                        data_dir.clone(),
                        events.clone(),
                        prior.clone(),
                    ));
                    let worker_env = crew_worker::NativeWorkerEnv {
                        store: Arc::clone(&self.store),
                        project_id: thread.project_id,
                        thread_id: spec.thread_id.clone(),
                        parent_checkout: spec.checkout.clone(),
                        run_dir: spec.run_dir.clone(),
                        data_dir,
                        admitted_plan: admitted.plan.clone(),
                        turn_policy: admitted.policy.clone(),
                        raw_endpoint_url: admitted.raw_endpoint_url.clone(),
                        credentials: Arc::clone(&self.credentials),
                        limits: self.limits.clone(),
                        coding_policy: coding_policy.clone(),
                        verification_profiles: self.verification_profiles.clone(),
                        events: events.clone(),
                    };
                    let crew_host = crew::CrewDelegationHost::new(
                        Arc::clone(&self.store),
                        spec.run_id.clone(),
                        crew_policy,
                        coding_policy,
                        self.verification_profiles.clone(),
                        events.clone(),
                        prior,
                        crew::CrewExecutorSource::Native(Box::new(worker_env)),
                    );
                    Arc::new(crew::LeadCrewHostPort(coding_host, crew_host))
                }
                Ok(thread) => Arc::new(ReadOnlyHostPort::new(
                    Arc::clone(&self.store),
                    thread.project_id,
                    spec.run_id.clone(),
                    spec.thread_id.clone(),
                    spec.checkout.clone(),
                )),
                Err(_) => Arc::new(NoToolsHost),
            }
        };

        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let run_id = spec.run_id.clone();
        let channel_cap = input.limits.stream_channel_capacity.max(1);
        let session_binding = (admitted.source == routing::RouteSource::ManagedProfile)
            .then(|| routing::encode_session_binding(&admitted.plan))
            .flatten();
        let max_context_tokens = admitted.plan.capabilities.max_context_tokens;
        let routed_transport = Arc::clone(&admitted.transport);
        let transport_dyn: Arc<dyn ModelTransport> = admitted.transport.clone();

        let task = tokio::spawn(async move {
            if let Some(binding) = session_binding
                && events.send(EngineEvent::Session(binding)).await.is_err()
            {
                return;
            }

            let (harness_tx, mut harness_rx) = mpsc::channel::<HarnessEvent>(channel_cap);
            let loop_cancel = task_cancel.clone();
            let mut loop_task = tokio::spawn(run_turn_with_host(
                input,
                transport_dyn,
                host,
                harness_tx,
                loop_cancel,
            ));
            let mut terminal_sent = false;

            loop {
                let next = tokio::select! {
                    biased;
                    _ = task_cancel.cancelled() => {
                        let _ = tokio::time::timeout(
                            std::time::Duration::from_secs(2),
                            &mut loop_task,
                        )
                        .await;
                        loop_task.abort();
                        if !terminal_sent {
                            let _ = events
                                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                                .await;
                        }
                        return;
                    }
                    event = harness_rx.recv() => event,
                };

                let Some(event) = next else {
                    break;
                };

                let event = match event {
                    HarnessEvent::Finished(TurnOutcome::Failed(message)) => {
                        HarnessEvent::Finished(TurnOutcome::Failed(admitted.scrub(&message)))
                    }
                    other => other,
                };

                let is_completed = matches!(event, HarnessEvent::Finished(TurnOutcome::Completed));
                let is_terminal = matches!(event, HarnessEvent::Finished(_));

                if is_completed && let Some(normalized) = routed_transport.take_usage() {
                    let mut thread_usage = to_thread_usage(&normalized);
                    thread_usage.context_window = max_context_tokens;
                    if events.send(EngineEvent::Usage(thread_usage)).await.is_err() {
                        task_cancel.cancel();
                        loop_task.abort();
                        return;
                    }
                }

                for mapped in map_harness_events(&run_id, event) {
                    tokio::select! {
                        biased;
                        _ = task_cancel.cancelled() => {
                            loop_task.abort();
                            if !terminal_sent {
                                let _ = events
                                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                                    .await;
                            }
                            return;
                        }
                        sent = events.send(mapped) => {
                            if sent.is_err() {
                                task_cancel.cancel();
                                loop_task.abort();
                                return;
                            }
                        }
                    }
                }
                if is_terminal {
                    terminal_sent = true;
                    break;
                }
            }

            let _ = (&mut loop_task).await;
            if !terminal_sent {
                let outcome = if task_cancel.is_cancelled() {
                    EngineOutcome::Cancelled
                } else {
                    EngineOutcome::Failed("harness loop exited without a terminal event".into())
                };
                let _ = events.send(EngineEvent::Finished(outcome)).await;
            }
        });

        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

#[cfg(test)]
mod catalog_probe_tests;
#[cfg(test)]
mod tests;
