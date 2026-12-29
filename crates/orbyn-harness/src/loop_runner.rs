//! Bounded multi-step turn execution loop with cancel-first select, serial tool
//! execution via `HostPort`, and at-most-once terminal events.

use std::collections::HashSet;
use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::event::{HarnessEvent, TurnInput, TurnOutcome};
use crate::model::{ModelChunk, ModelTransport};
use crate::tools::{HostPort, NoToolsHost, ToolOutcome, ToolProposal, ToolResult};

enum StepOutcome {
    Done(Vec<ToolProposal>),
    Terminate(Option<TurnOutcome>),
}

/// Ensures the spawned transport task is always cancelled and aborted if the step is dropped.
struct TransportGuard {
    cancel: CancellationToken,
    task: Option<JoinHandle<Result<(), String>>>,
}

impl TransportGuard {
    fn new(cancel: CancellationToken, task: JoinHandle<Result<(), String>>) -> Self {
        Self {
            cancel,
            task: Some(task),
        }
    }

    fn abort(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    async fn abort_and_reclaim(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    fn take_task(&mut self) -> Option<JoinHandle<Result<(), String>>> {
        self.task.take()
    }
}

impl Drop for TransportGuard {
    fn drop(&mut self) {
        self.abort();
    }
}

struct TurnState {
    output_bytes: usize,
    emitted_events: usize,
    terminal_emitted: bool,
    max_events: usize,
    max_output_bytes: usize,
    seen_call_ids: HashSet<String>,
}

impl TurnState {
    fn check_output_bytes(&mut self, delta_len: usize) -> Result<(), Option<TurnOutcome>> {
        self.output_bytes = self.output_bytes.saturating_add(delta_len);
        if self.output_bytes > self.max_output_bytes {
            return Err(Some(TurnOutcome::Failed(format!(
                "harness output limit exceeded ({} bytes)",
                self.max_output_bytes
            ))));
        }
        Ok(())
    }

    async fn emit(
        &mut self,
        events: &mpsc::Sender<HarnessEvent>,
        cancel: &CancellationToken,
        event: HarnessEvent,
    ) -> Result<(), Option<TurnOutcome>> {
        if self.emitted_events >= self.max_events {
            return Err(Some(TurnOutcome::Failed(format!(
                "harness event limit exceeded ({} events)",
                self.max_events
            ))));
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(Some(TurnOutcome::Cancelled)),
            sent = events.send(event) => {
                if sent.is_ok() {
                    self.emitted_events += 1;
                    Ok(())
                } else {
                    self.terminal_emitted = true;
                    Err(None)
                }
            }
        }
    }

    async fn close_open_messages(
        &mut self,
        events: &mpsc::Sender<HarnessEvent>,
        cancel: &CancellationToken,
        leftover_open: &mut bool,
        leftover_id: &str,
        text_started: &mut bool,
        message_id: &str,
    ) -> Result<(), Option<TurnOutcome>> {
        if *leftover_open {
            let end = HarnessEvent::Leftover(Box::new(HarnessEvent::TextEnd {
                message_id: leftover_id.to_owned(),
            }));
            self.emit(events, cancel, end).await?;
            *leftover_open = false;
        }
        if *text_started {
            let end = HarnessEvent::TextEnd {
                message_id: message_id.to_owned(),
            };
            self.emit(events, cancel, end).await?;
            *text_started = false;
        }
        Ok(())
    }
}

/// Runs one bounded model turn with `NoToolsHost` (denying all tool proposals).
pub async fn run_turn(
    input: TurnInput,
    transport: Arc<dyn ModelTransport>,
    events: mpsc::Sender<HarnessEvent>,
    cancel: CancellationToken,
) {
    run_turn_with_host(input, transport, Arc::new(NoToolsHost), events, cancel).await;
}

/// Runs one bounded multi-step model turn and emits framed `HarnessEvent`s onto `events`.
///
/// Guarantees:
/// - Validates finite `TurnLimits` before invoking the transport.
/// - Cancels promptly even under downstream channel backpressure (`biased;` select).
/// - Never leaks the spawned transport task if the turn is aborted or dropped.
/// - Executes tool proposals serially in deterministic order via `host` and feeds
///   paired `ToolResult`s into the next step up to `input.limits.max_steps`.
/// - Emits at most one `HarnessEvent::Finished(...)` terminal event and drops late chunks.
pub async fn run_turn_with_host(
    input: TurnInput,
    transport: Arc<dyn ModelTransport>,
    host: Arc<dyn HostPort>,
    events: mpsc::Sender<HarnessEvent>,
    cancel: CancellationToken,
) {
    if let Err(err) = input.limits.validate() {
        let _ = events
            .send(HarnessEvent::Finished(TurnOutcome::Failed(err.to_string())))
            .await;
        return;
    }

    if cancel.is_cancelled() {
        let _ = events
            .send(HarnessEvent::Finished(TurnOutcome::Cancelled))
            .await;
        return;
    }

    let mut state = TurnState {
        output_bytes: 0,
        emitted_events: 0,
        terminal_emitted: false,
        max_events: input.limits.max_events,
        max_output_bytes: input.limits.max_output_bytes,
        seen_call_ids: HashSet::new(),
    };

    let max_steps = input.limits.max_steps;
    let mut input = Arc::new(input);
    let mut final_outcome: Option<TurnOutcome> = None;

    for step_num in 1..=max_steps {
        if cancel.is_cancelled() {
            final_outcome = Some(TurnOutcome::Cancelled);
            break;
        }

        let proposals = match run_model_step(
            &input,
            step_num,
            Arc::clone(&transport),
            &events,
            &cancel,
            &mut state,
        )
        .await
        {
            StepOutcome::Done(proposals) => proposals,
            StepOutcome::Terminate(outcome) => {
                final_outcome = outcome;
                break;
            }
        };

        if proposals.is_empty() {
            final_outcome = Some(TurnOutcome::Completed);
            break;
        }

        if let Err(early) =
            execute_step_tools(&mut input, proposals, &host, &events, &cancel, &mut state).await
        {
            final_outcome = early;
            break;
        }

        if step_num == max_steps {
            final_outcome = Some(TurnOutcome::Failed(format!(
                "harness step limit exceeded ({max_steps} steps)"
            )));
            break;
        }
    }

    if !state.terminal_emitted
        && let Some(outcome) = final_outcome
    {
        let _ = events.send(HarnessEvent::Finished(outcome)).await;
    }
}

async fn execute_step_tools(
    input: &mut Arc<TurnInput>,
    proposals: Vec<ToolProposal>,
    host: &Arc<dyn HostPort>,
    events: &mpsc::Sender<HarnessEvent>,
    cancel: &CancellationToken,
    state: &mut TurnState,
) -> Result<(), Option<TurnOutcome>> {
    for proposal in proposals {
        let call_event = HarnessEvent::ToolCall {
            call_id: proposal.call_id.clone(),
            name: proposal.name.clone(),
            arguments: proposal.arguments.clone(),
        };
        state.emit(events, cancel, call_event).await?;

        let tool_cancel = cancel.child_token();
        let outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                tool_cancel.cancel();
                return Err(Some(TurnOutcome::Cancelled));
            }
            outcome = host.execute_tool(proposal.clone(), tool_cancel.clone()) => outcome,
        };

        if matches!(outcome, ToolOutcome::Cancelled) || cancel.is_cancelled() {
            return Err(Some(TurnOutcome::Cancelled));
        }

        let result_event = HarnessEvent::ToolResult {
            call_id: proposal.call_id.clone(),
            name: proposal.name.clone(),
            outcome: outcome.clone(),
        };
        state.emit(events, cancel, result_event).await?;

        Arc::make_mut(input).tool_results.push(ToolResult {
            call_id: proposal.call_id,
            name: proposal.name,
            arguments: Some(proposal.arguments),
            outcome,
        });
    }
    Ok(())
}

async fn run_model_step(
    input: &Arc<TurnInput>,
    step_num: usize,
    transport: Arc<dyn ModelTransport>,
    events: &mpsc::Sender<HarnessEvent>,
    cancel: &CancellationToken,
    state: &mut TurnState,
) -> StepOutcome {
    let inner_cancel = cancel.child_token();
    let (chunk_tx, mut chunk_rx) =
        mpsc::channel::<ModelChunk>(input.limits.stream_channel_capacity);
    let transport_input = Arc::clone(input);
    let transport_cancel = inner_cancel.clone();
    let transport_task: JoinHandle<Result<(), String>> = tokio::spawn(async move {
        transport
            .stream_turn(transport_input.as_ref(), chunk_tx, transport_cancel)
            .await
    });
    let mut transport_guard = TransportGuard::new(inner_cancel.clone(), transport_task);

    let message_id = format!("harness-{}-msg-{step_num}", input.run_id);
    let leftover_id = format!("harness-{}-step-{step_num}-leftover", input.run_id);
    let mut text_started = false;
    let mut leftover_open = false;
    let mut proposals = Vec::new();

    let loop_result: Option<StepOutcome> = loop {
        let next_chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                break Some(StepOutcome::Terminate(Some(TurnOutcome::Cancelled)));
            }
            chunk = chunk_rx.recv() => chunk,
        };

        let Some(chunk) = next_chunk else {
            break None;
        };

        match chunk {
            ModelChunk::LeftoverText(delta) => {
                if let Err(early) = state.check_output_bytes(delta.len()) {
                    break Some(StepOutcome::Terminate(early));
                }
                if !leftover_open {
                    let start = HarnessEvent::Leftover(Box::new(HarnessEvent::TextStart {
                        message_id: leftover_id.clone(),
                    }));
                    if let Err(early) = state.emit(events, cancel, start).await {
                        break Some(StepOutcome::Terminate(early));
                    }
                    leftover_open = true;
                }
                let content = HarnessEvent::Leftover(Box::new(HarnessEvent::TextDelta {
                    message_id: leftover_id.clone(),
                    delta,
                }));
                if let Err(early) = state.emit(events, cancel, content).await {
                    break Some(StepOutcome::Terminate(early));
                }
            }
            ModelChunk::TextDelta(delta) => {
                if leftover_open {
                    let end = HarnessEvent::Leftover(Box::new(HarnessEvent::TextEnd {
                        message_id: leftover_id.clone(),
                    }));
                    if let Err(early) = state.emit(events, cancel, end).await {
                        break Some(StepOutcome::Terminate(early));
                    }
                    leftover_open = false;
                }
                if let Err(early) = state.check_output_bytes(delta.len()) {
                    break Some(StepOutcome::Terminate(early));
                }
                if !text_started {
                    let start = HarnessEvent::TextStart {
                        message_id: message_id.clone(),
                    };
                    if let Err(early) = state.emit(events, cancel, start).await {
                        break Some(StepOutcome::Terminate(early));
                    }
                    text_started = true;
                }
                let content = HarnessEvent::TextDelta {
                    message_id: message_id.clone(),
                    delta,
                };
                if let Err(early) = state.emit(events, cancel, content).await {
                    break Some(StepOutcome::Terminate(early));
                }
            }
            ModelChunk::ToolCall(proposal) => {
                if proposal.call_id.trim().is_empty() {
                    break Some(StepOutcome::Terminate(Some(TurnOutcome::Failed(
                        "tool proposal has empty call_id".into(),
                    ))));
                }
                if !state.seen_call_ids.insert(proposal.call_id.clone()) {
                    break Some(StepOutcome::Terminate(Some(TurnOutcome::Failed(format!(
                        "duplicate tool call id in turn: {}",
                        proposal.call_id
                    )))));
                }
                if proposals.len() >= state.max_events {
                    break Some(StepOutcome::Terminate(Some(TurnOutcome::Failed(format!(
                        "harness tool proposal limit exceeded ({} proposals)",
                        state.max_events
                    )))));
                }
                proposals.push(proposal);
            }
            ModelChunk::Complete => {
                match state
                    .close_open_messages(
                        events,
                        cancel,
                        &mut leftover_open,
                        &leftover_id,
                        &mut text_started,
                        &message_id,
                    )
                    .await
                {
                    Ok(()) => break Some(StepOutcome::Done(std::mem::take(&mut proposals))),
                    Err(early) => break Some(StepOutcome::Terminate(early)),
                }
            }
            ModelChunk::Error(message) => {
                break Some(StepOutcome::Terminate(Some(TurnOutcome::Failed(message))));
            }
        }
    };

    drop(chunk_rx);

    if let Some(result) = loop_result {
        if matches!(&result, StepOutcome::Done(_)) {
            // Complete can reach us while another worker is still publishing
            // usage in the producer's final poll. Join before advancing or
            // announcing completion, but let cancellation interrupt the wait.
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return StepOutcome::Terminate(Some(TurnOutcome::Cancelled)),
                _ = transport_guard.abort_and_reclaim() => {}
            }
        } else {
            transport_guard.abort();
        }
        return result;
    }

    if let Some(mut task) = transport_guard.take_task() {
        let join_result = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                inner_cancel.cancel();
                task.abort();
                None
            }
            res = &mut task => Some(res),
        };
        inner_cancel.cancel();
        match join_result {
            None => StepOutcome::Terminate(Some(TurnOutcome::Cancelled)),
            Some(Ok(Ok(()))) => match state
                .close_open_messages(
                    events,
                    cancel,
                    &mut leftover_open,
                    &leftover_id,
                    &mut text_started,
                    &message_id,
                )
                .await
            {
                Ok(()) => StepOutcome::Done(proposals),
                Err(early) => StepOutcome::Terminate(early),
            },
            Some(Ok(Err(err))) => StepOutcome::Terminate(Some(TurnOutcome::Failed(err))),
            Some(Err(join_err)) => StepOutcome::Terminate(Some(TurnOutcome::Failed(format!(
                "model transport task failed: {join_err}"
            )))),
        }
    } else {
        StepOutcome::Done(proposals)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;
    use crate::event::TurnLimits;

    struct PtrTrackingTransport(Mutex<Vec<(usize, usize)>>);

    #[async_trait]
    impl ModelTransport for PtrTrackingTransport {
        async fn stream_turn(
            &self,
            input: &TurnInput,
            chunks: mpsc::Sender<ModelChunk>,
            _cancel: CancellationToken,
        ) -> Result<(), String> {
            self.0.lock().unwrap().push((
                input.context.as_ptr() as usize,
                input.user_prompt.as_ptr() as usize,
            ));
            let step = input.tool_results.len();
            if step < 2 {
                let _ = chunks
                    .send(ModelChunk::ToolCall(ToolProposal {
                        call_id: format!("c-{step}"),
                        name: "noop".into(),
                        arguments: serde_json::json!({}),
                    }))
                    .await;
            }
            let _ = chunks.send(ModelChunk::Complete).await;
            Ok(())
        }
    }

    #[tokio::test]
    async fn multi_step_loop_reuses_turn_input_allocations_without_cloning() {
        let transport = Arc::new(PtrTrackingTransport(Mutex::new(Vec::new())));
        let (tx, mut rx) = mpsc::channel(32);
        let input = TurnInput {
            images: Vec::new(),
            run_id: "r1".into(),
            thread_id: "t1".into(),
            user_prompt: "prompt".repeat(32),
            context: "ctx".repeat(128),
            model: None,
            limits: TurnLimits::default(),
            tool_results: Vec::new(),
        };
        let expected = (
            input.context.as_ptr() as usize,
            input.user_prompt.as_ptr() as usize,
        );
        run_turn(input, transport.clone(), tx, CancellationToken::new()).await;
        while rx.recv().await.is_some() {}
        let seen = transport.0.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen.iter().all(|&ptrs| ptrs == expected));
    }
}
