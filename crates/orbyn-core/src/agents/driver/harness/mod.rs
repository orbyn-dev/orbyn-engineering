//! Direct provider profiles, destination-bound credentials, and the test-only
//! scripted `EngineDriver` adapter over `orbyn-harness`.

pub mod conformance;
pub mod connections;
pub mod context_usage;
pub mod credentials;
pub mod crew_delegation;
pub mod custom_probe;
pub mod edit_host;
mod messages_thinking;
pub mod native_driver;
pub mod profiles;
pub mod qualification;
pub mod receipts;
mod request_budget;
pub mod responses_transport;
pub mod transport;
pub mod verify_cmd;

pub use connections::{
    DiscoverModelsSpec, EffectiveModelSelection, EffectiveScope, HarnessConnectionError,
    HarnessConnectionsManager, ManagedProviderProfile, ProfileConnectionTestResult,
    ScopeModelSelection, UpsertProfileSpec,
};
pub use context_usage::{build_harness_context_from_store, to_thread_usage};
pub use credentials::{
    CredentialError, HARNESS_SECRET_KEY, HarnessCredentialResolver, InstanceSecretHarnessResolver,
    MemoryHarnessCredentialResolver, RedactedSecret, canonical_harness_credential_ref,
    is_harness_managed_credential_ref, validate_secret_value,
};
pub use custom_probe::{
    DiscoverModelsResult, ProbeOutcome, ProbePolicy, ProbeStatus, discover_models_for_endpoint,
    probe_custom_endpoint, probe_custom_endpoint_at_revision,
};
pub use edit_host::{
    ApprovalDecision, ApprovedEditHostPort, EditApprovalGate, EditError, EditGrantBinding,
    EditGrantToken, revert_approved_edit, sha256_hex,
};
pub use native_driver::{
    DELEGATE_CREW_TOOL_NAME, ORBYN_HARNESS_ENGINE_ID, OrbynHarnessConfig, OrbynHarnessDriver,
    default_crew_delegation_policy, delegate_crew_tool_definition, edit_file_tool_definition,
    read_file_tool_definition, run_verification_tool_definition,
};
pub use profiles::{ProfileError, ProviderProfileRegistry};
pub use receipts::{StepReceiptCoordinator, canonical_request_digest, redact_and_bound_result};
pub use responses_transport::{OpenAiResponsesTransport, ResponsesTransportError};
pub use transport::{AnthropicMessagesTransport, OpenAiChatTransport, TransportError};
pub use verify_cmd::{
    ApprovedVerificationProfile, BoundedVerificationHost, CommandApprovalDecision,
    CommandApprovalGate, HostConfinementCapability, VerificationOutcome,
    probe_verification_confinement,
};

#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod receipt_tests;

use orbyn_contracts::AgUiEvent;
use orbyn_harness::{HarnessEvent, ToolOutcome, TurnInput, TurnLimits, TurnOutcome};

use crate::agents::driver::{EngineEvent, EngineOutcome, RunSpec};

#[cfg(any(test, feature = "harness-test-driver"))]
use std::path::{Path, PathBuf};
#[cfg(any(test, feature = "harness-test-driver"))]
use std::sync::Arc;

#[cfg(any(test, feature = "harness-test-driver"))]
use async_trait::async_trait;
#[cfg(any(test, feature = "harness-test-driver"))]
use orbyn_contracts::{AuthState, EngineCapabilities, EngineTier};
#[cfg(any(test, feature = "harness-test-driver"))]
use orbyn_harness::{HostPort, ModelTransport, NoToolsHost, ScriptedModel, run_turn_with_host};
#[cfg(any(test, feature = "harness-test-driver"))]
use tokio::sync::mpsc;
#[cfg(any(test, feature = "harness-test-driver"))]
use tokio_util::sync::CancellationToken;

#[cfg(any(test, feature = "harness-test-driver"))]
use crate::agents::driver::{EngineDescriptor, EngineDriver, EngineProbe, RunHandle};
#[cfg(any(test, feature = "harness-test-driver"))]
use crate::error::Result;
#[cfg(any(test, feature = "harness-test-driver"))]
use crate::store::Store;

pub mod host_port;
pub use host_port::ReadOnlyHostPort;

/// Engine identifier registered only when both the compile-time feature and
/// `ORBYN_HARNESS_SCRIPTED_TEST=1` are enabled.
#[cfg(any(test, feature = "harness-test-driver"))]
pub const SCRIPTED_HARNESS_ID: &str = "orbyn-harness-scripted";

/// Test-only `EngineDriver` that routes a turn through `orbyn-harness::run_turn_with_host`.
#[cfg(any(test, feature = "harness-test-driver"))]
pub struct ScriptedHarnessDriver {
    transport: Arc<dyn ModelTransport>,
    store: Option<Arc<Store>>,
    limits: TurnLimits,
}

#[cfg(any(test, feature = "harness-test-driver"))]
impl ScriptedHarnessDriver {
    /// Creates a scripted driver backed by any `ModelTransport`.
    pub fn new(transport: Arc<dyn ModelTransport>) -> Self {
        Self {
            transport,
            store: None,
            limits: TurnLimits::default(),
        }
    }

    /// Attaches `store` so tool proposals route through the governed `ReadOnlyHostPort`.
    pub fn with_store(mut self, store: Arc<Store>) -> Self {
        self.store = Some(store);
        self
    }

    /// Overrides the finite `TurnLimits` passed to `orbyn-harness::run_turn_with_host`.
    pub fn with_limits(mut self, limits: TurnLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Creates a scripted driver driven by `[harness:...]` directives in `user_prompt`.
    pub fn from_prompt_directives() -> Self {
        Self::new(Arc::new(ScriptedModel::from_prompt_directives()))
    }
}

fn service_data_dir(spec: &RunSpec) -> Option<PathBuf> {
    // Core creates each run in <data>/runs/<id>, even without confinement.
    spec.confine.as_ref().map(|c| c.data.clone()).or_else(|| {
        spec.run_dir
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    })
}

/// Translates `RunSpec` into the pure `orbyn-harness` `TurnInput`.
///
/// Keeps `user_prompt` and `context` separate and excludes internal URLs,
/// scratch paths, engine options, attachments, and confinement descriptors.
pub fn translate_run_spec(spec: &RunSpec, limits: TurnLimits) -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: spec.run_id.clone(),
        thread_id: spec.thread_id.clone(),
        user_prompt: spec.user_prompt.clone(),
        context: spec.context.clone(),
        model: spec.model.clone(),
        limits,
        tool_results: Vec::new(),
    }
}

fn format_tool_outcome(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Completed { content, .. } => content,
        ToolOutcome::Denied { reason } => format!("denied: {reason}"),
        ToolOutcome::Failed { reason } => format!("failed: {reason}"),
        ToolOutcome::Cancelled => "cancelled".into(),
    }
}

pub(crate) fn map_harness_events(run_id: &str, event: HarnessEvent) -> Vec<EngineEvent> {
    match event {
        HarnessEvent::TextStart { message_id } => {
            vec![EngineEvent::Agui(AgUiEvent::TextMessageStart {
                message_id,
                role: "assistant".into(),
            })]
        }
        HarnessEvent::TextDelta { message_id, delta } => {
            vec![EngineEvent::Agui(AgUiEvent::TextMessageContent {
                message_id,
                delta,
            })]
        }
        HarnessEvent::TextEnd { message_id } => {
            vec![EngineEvent::Agui(AgUiEvent::TextMessageEnd { message_id })]
        }
        HarnessEvent::ToolCall {
            call_id,
            name,
            arguments,
        } => {
            let args_delta = serde_json::to_string(&arguments).unwrap_or_else(|_| "{}".into());
            vec![
                EngineEvent::Agui(AgUiEvent::ToolCallStart {
                    tool_call_id: call_id.clone(),
                    tool_call_name: name,
                }),
                EngineEvent::Agui(AgUiEvent::ToolCallArgs {
                    tool_call_id: call_id.clone(),
                    delta: args_delta,
                }),
                EngineEvent::Agui(AgUiEvent::ToolCallEnd {
                    tool_call_id: call_id,
                }),
            ]
        }
        HarnessEvent::ToolResult {
            call_id, outcome, ..
        } => vec![EngineEvent::Agui(AgUiEvent::ToolCallResult {
            message_id: format!("harness-{run_id}-tool-{call_id}"),
            tool_call_id: call_id,
            content: format_tool_outcome(outcome),
            role: Some("tool".into()),
        })],
        HarnessEvent::Leftover(inner) => map_harness_events(run_id, *inner)
            .into_iter()
            .map(|mapped| EngineEvent::Leftover(Box::new(mapped)))
            .collect(),
        HarnessEvent::Finished(TurnOutcome::Completed) => {
            vec![EngineEvent::Finished(EngineOutcome::Completed)]
        }
        HarnessEvent::Finished(TurnOutcome::Cancelled) => {
            vec![EngineEvent::Finished(EngineOutcome::Cancelled)]
        }
        HarnessEvent::Finished(TurnOutcome::Failed(message)) => {
            vec![EngineEvent::Finished(EngineOutcome::Failed(message))]
        }
    }
}

#[cfg(any(test, feature = "harness-test-driver"))]
#[async_trait]
impl EngineDriver for ScriptedHarnessDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: SCRIPTED_HARNESS_ID.into(),
            name: "Orbyn Harness (Scripted Test)".into(),
            tier: EngineTier::Native,
            capabilities: EngineCapabilities {
                streaming: true,
                ..Default::default()
            },
        }
    }

    fn start_dir(&self, _root: &Path, checkout: &Path, _session: Option<&str>) -> Option<PathBuf> {
        Some(checkout.to_path_buf())
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some(PathBuf::from("orbyn-harness")),
            version: Some("0.1.0-scripted".into()),
            auth: Some(AuthState::NotApplicable),
            ..EngineProbe::default()
        }
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let transport = Arc::clone(&self.transport);
        let input = translate_run_spec(&spec, self.limits.clone());
        let run_id = spec.run_id.clone();
        let host: Arc<dyn HostPort> = match self.store.as_ref() {
            Some(store) => match store.thread(&spec.thread_id) {
                Ok(thread) => Arc::new(
                    ReadOnlyHostPort::new(
                        Arc::clone(store),
                        thread.project_id,
                        spec.run_id.clone(),
                        spec.thread_id.clone(),
                        spec.checkout.clone(),
                    )
                    .with_data_dir(service_data_dir(&spec)),
                ),
                Err(_) => Arc::new(NoToolsHost),
            },
            None => Arc::new(NoToolsHost),
        };
        let channel_cap = input.limits.stream_channel_capacity.max(1);

        let task = tokio::spawn(async move {
            let (harness_tx, mut harness_rx) = mpsc::channel::<HarnessEvent>(channel_cap);
            let loop_cancel = task_cancel.clone();
            let mut loop_task = tokio::spawn(run_turn_with_host(
                input,
                transport,
                host,
                harness_tx,
                loop_cancel,
            ));
            let mut terminal_sent = false;

            loop {
                let next = tokio::select! {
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
                    event = harness_rx.recv() => event,
                };

                let Some(event) = next else {
                    break;
                };

                let is_terminal = matches!(event, HarnessEvent::Finished(_));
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
mod host_port_tests;
#[cfg(test)]
mod tests;
