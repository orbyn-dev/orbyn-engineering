//! Direct provider profiles, destination-bound credentials, and the test-only
//! scripted `EngineDriver` adapter over `orbyn-harness`.

pub mod credentials;
pub mod profiles;

pub use credentials::{
    CredentialError, HarnessCredentialResolver, InstanceSecretHarnessResolver,
    MemoryHarnessCredentialResolver, RedactedSecret,
};
pub use profiles::{ProfileError, ProviderProfileRegistry};

#[cfg(test)]
mod profile_tests;

#[cfg(any(test, feature = "harness-test-driver"))]
use std::path::{Path, PathBuf};
#[cfg(any(test, feature = "harness-test-driver"))]
use std::sync::Arc;

#[cfg(any(test, feature = "harness-test-driver"))]
use async_trait::async_trait;
#[cfg(any(test, feature = "harness-test-driver"))]
use orbyn_contracts::{AgUiEvent, AuthState, EngineCapabilities, EngineTier};
#[cfg(any(test, feature = "harness-test-driver"))]
use orbyn_harness::{
    HarnessEvent, ModelTransport, ScriptedModel, TurnInput, TurnLimits, TurnOutcome, run_turn,
};
#[cfg(any(test, feature = "harness-test-driver"))]
use tokio::sync::mpsc;
#[cfg(any(test, feature = "harness-test-driver"))]
use tokio_util::sync::CancellationToken;

#[cfg(any(test, feature = "harness-test-driver"))]
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle, RunSpec,
};
#[cfg(any(test, feature = "harness-test-driver"))]
use crate::error::Result;

/// Engine identifier registered only when both the compile-time feature and
/// `ORBYN_HARNESS_SCRIPTED_TEST=1` are enabled.
#[cfg(any(test, feature = "harness-test-driver"))]
pub const SCRIPTED_HARNESS_ID: &str = "orbyn-harness-scripted";

/// Test-only `EngineDriver` that routes a turn through `orbyn-harness::run_turn`.
#[cfg(any(test, feature = "harness-test-driver"))]
pub struct ScriptedHarnessDriver {
    transport: Arc<dyn ModelTransport>,
    limits: TurnLimits,
}

#[cfg(any(test, feature = "harness-test-driver"))]
impl ScriptedHarnessDriver {
    /// Creates a scripted driver backed by any `ModelTransport`.
    pub fn new(transport: Arc<dyn ModelTransport>) -> Self {
        Self {
            transport,
            limits: TurnLimits::default(),
        }
    }

    /// Overrides the finite `TurnLimits` passed to `orbyn-harness::run_turn`.
    pub fn with_limits(mut self, limits: TurnLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Creates a scripted driver driven by `[harness:...]` directives in `user_prompt`.
    pub fn from_prompt_directives() -> Self {
        Self::new(Arc::new(ScriptedModel::from_prompt_directives()))
    }
}

/// Translates `RunSpec` into the pure `orbyn-harness` `TurnInput`.
///
/// Keeps `user_prompt` and `context` separate and excludes internal URLs,
/// scratch paths, engine options, attachments, and confinement descriptors.
#[cfg(any(test, feature = "harness-test-driver"))]
pub fn translate_run_spec(spec: &RunSpec, limits: TurnLimits) -> TurnInput {
    TurnInput {
        run_id: spec.run_id.clone(),
        thread_id: spec.thread_id.clone(),
        user_prompt: spec.user_prompt.clone(),
        context: spec.context.clone(),
        model: spec.model.clone(),
        limits,
    }
}

#[cfg(any(test, feature = "harness-test-driver"))]
fn map_harness_event(event: HarnessEvent) -> EngineEvent {
    match event {
        HarnessEvent::TextStart { message_id } => EngineEvent::Agui(AgUiEvent::TextMessageStart {
            message_id,
            role: "assistant".into(),
        }),
        HarnessEvent::TextDelta { message_id, delta } => {
            EngineEvent::Agui(AgUiEvent::TextMessageContent { message_id, delta })
        }
        HarnessEvent::TextEnd { message_id } => {
            EngineEvent::Agui(AgUiEvent::TextMessageEnd { message_id })
        }
        HarnessEvent::Leftover(inner) => EngineEvent::Leftover(Box::new(map_harness_event(*inner))),
        HarnessEvent::Finished(TurnOutcome::Completed) => {
            EngineEvent::Finished(EngineOutcome::Completed)
        }
        HarnessEvent::Finished(TurnOutcome::Cancelled) => {
            EngineEvent::Finished(EngineOutcome::Cancelled)
        }
        HarnessEvent::Finished(TurnOutcome::Failed(message)) => {
            EngineEvent::Finished(EngineOutcome::Failed(message))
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
        let channel_cap = input.limits.stream_channel_capacity.max(1);

        let task = tokio::spawn(async move {
            let (harness_tx, mut harness_rx) = mpsc::channel::<HarnessEvent>(channel_cap);
            let loop_cancel = task_cancel.clone();
            let mut loop_task = tokio::spawn(run_turn(input, transport, harness_tx, loop_cancel));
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
                let mapped = map_harness_event(event);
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
                        if is_terminal {
                            terminal_sent = true;
                            break;
                        }
                    }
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
mod tests;
