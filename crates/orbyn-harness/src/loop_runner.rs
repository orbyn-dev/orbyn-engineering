//! Bounded single-turn execution loop with cancel-first select and at-most-once terminal events.

use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::event::{HarnessEvent, TurnInput, TurnOutcome};
use crate::model::{ModelChunk, ModelTransport};

enum SendOutcome {
    Sent,
    Cancelled,
    Closed,
    EventLimitExceeded,
}

enum CloseOutcome {
    ClosedAll,
    Cancelled,
    ChannelClosed,
    EventLimitExceeded,
}

/// Ensures the spawned transport task is always cancelled and aborted if `run_turn` is dropped.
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

    fn take_task(&mut self) -> Option<JoinHandle<Result<(), String>>> {
        self.task.take()
    }
}

impl Drop for TransportGuard {
    fn drop(&mut self) {
        self.abort();
    }
}

/// Runs one bounded model turn and emits framed `HarnessEvent`s onto `events`.
///
/// Guarantees:
/// - Validates finite `TurnLimits` before invoking the transport.
/// - Cancels promptly even under downstream channel backpressure (`biased;` select).
/// - Never leaks the spawned transport task if `run_turn` is aborted or dropped.
/// - Emits at most one `HarnessEvent::Finished(...)` terminal event and drops late chunks.
pub async fn run_turn(
    input: TurnInput,
    transport: Arc<dyn ModelTransport>,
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

    let inner_cancel = cancel.child_token();
    let (chunk_tx, mut chunk_rx) =
        mpsc::channel::<ModelChunk>(input.limits.stream_channel_capacity);
    let transport_input = input.clone();
    let transport_cancel = inner_cancel.clone();
    let transport_task: JoinHandle<Result<(), String>> = tokio::spawn(async move {
        transport
            .stream_turn(&transport_input, chunk_tx, transport_cancel)
            .await
    });
    let mut transport_guard = TransportGuard::new(inner_cancel.clone(), transport_task);

    let message_id = format!("harness-{}-msg-1", input.run_id);
    let leftover_id = format!("harness-{}-leftover", input.run_id);
    let mut text_started = false;
    let mut leftover_open = false;
    let mut output_bytes: usize = 0;
    let mut emitted_events: usize = 0;
    let mut terminal_emitted = false;
    let max_events = input.limits.max_events;
    let max_output_bytes = input.limits.max_output_bytes;

    let outcome = loop {
        let next_chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                break Some(TurnOutcome::Cancelled);
            }
            chunk = chunk_rx.recv() => chunk,
        };

        let Some(chunk) = next_chunk else {
            break None;
        };

        match chunk {
            ModelChunk::LeftoverText(delta) => {
                output_bytes = output_bytes.saturating_add(delta.len());
                if output_bytes > max_output_bytes {
                    break Some(TurnOutcome::Failed(format!(
                        "harness output limit exceeded ({max_output_bytes} bytes)"
                    )));
                }
                if !leftover_open {
                    let start = HarnessEvent::Leftover(Box::new(HarnessEvent::TextStart {
                        message_id: leftover_id.clone(),
                    }));
                    match send_non_terminal(
                        &events,
                        &cancel,
                        start,
                        &mut emitted_events,
                        max_events,
                    )
                    .await
                    {
                        SendOutcome::Sent => leftover_open = true,
                        SendOutcome::Cancelled => break Some(TurnOutcome::Cancelled),
                        SendOutcome::Closed => {
                            terminal_emitted = true;
                            break None;
                        }
                        SendOutcome::EventLimitExceeded => {
                            break Some(TurnOutcome::Failed(format!(
                                "harness event limit exceeded ({max_events} events)"
                            )));
                        }
                    }
                }
                let content = HarnessEvent::Leftover(Box::new(HarnessEvent::TextDelta {
                    message_id: leftover_id.clone(),
                    delta,
                }));
                match send_non_terminal(&events, &cancel, content, &mut emitted_events, max_events)
                    .await
                {
                    SendOutcome::Sent => {}
                    SendOutcome::Cancelled => break Some(TurnOutcome::Cancelled),
                    SendOutcome::Closed => {
                        terminal_emitted = true;
                        break None;
                    }
                    SendOutcome::EventLimitExceeded => {
                        break Some(TurnOutcome::Failed(format!(
                            "harness event limit exceeded ({max_events} events)"
                        )));
                    }
                }
            }
            ModelChunk::TextDelta(delta) => {
                if leftover_open {
                    let end = HarnessEvent::Leftover(Box::new(HarnessEvent::TextEnd {
                        message_id: leftover_id.clone(),
                    }));
                    match send_non_terminal(&events, &cancel, end, &mut emitted_events, max_events)
                        .await
                    {
                        SendOutcome::Sent => leftover_open = false,
                        SendOutcome::Cancelled => break Some(TurnOutcome::Cancelled),
                        SendOutcome::Closed => {
                            terminal_emitted = true;
                            break None;
                        }
                        SendOutcome::EventLimitExceeded => {
                            break Some(TurnOutcome::Failed(format!(
                                "harness event limit exceeded ({max_events} events)"
                            )));
                        }
                    }
                }
                output_bytes = output_bytes.saturating_add(delta.len());
                if output_bytes > max_output_bytes {
                    break Some(TurnOutcome::Failed(format!(
                        "harness output limit exceeded ({max_output_bytes} bytes)"
                    )));
                }
                if !text_started {
                    let start = HarnessEvent::TextStart {
                        message_id: message_id.clone(),
                    };
                    match send_non_terminal(
                        &events,
                        &cancel,
                        start,
                        &mut emitted_events,
                        max_events,
                    )
                    .await
                    {
                        SendOutcome::Sent => text_started = true,
                        SendOutcome::Cancelled => break Some(TurnOutcome::Cancelled),
                        SendOutcome::Closed => {
                            terminal_emitted = true;
                            break None;
                        }
                        SendOutcome::EventLimitExceeded => {
                            break Some(TurnOutcome::Failed(format!(
                                "harness event limit exceeded ({max_events} events)"
                            )));
                        }
                    }
                }
                let content = HarnessEvent::TextDelta {
                    message_id: message_id.clone(),
                    delta,
                };
                match send_non_terminal(&events, &cancel, content, &mut emitted_events, max_events)
                    .await
                {
                    SendOutcome::Sent => {}
                    SendOutcome::Cancelled => break Some(TurnOutcome::Cancelled),
                    SendOutcome::Closed => {
                        terminal_emitted = true;
                        break None;
                    }
                    SendOutcome::EventLimitExceeded => {
                        break Some(TurnOutcome::Failed(format!(
                            "harness event limit exceeded ({max_events} events)"
                        )));
                    }
                }
            }
            ModelChunk::Complete => {
                match close_open_messages(
                    &events,
                    &cancel,
                    &mut leftover_open,
                    &leftover_id,
                    &mut text_started,
                    &message_id,
                    &mut emitted_events,
                    max_events,
                )
                .await
                {
                    CloseOutcome::ClosedAll => break Some(TurnOutcome::Completed),
                    CloseOutcome::Cancelled => break Some(TurnOutcome::Cancelled),
                    CloseOutcome::ChannelClosed => {
                        terminal_emitted = true;
                        break None;
                    }
                    CloseOutcome::EventLimitExceeded => {
                        break Some(TurnOutcome::Failed(format!(
                            "harness event limit exceeded ({max_events} events)"
                        )));
                    }
                }
            }
            ModelChunk::Error(message) => {
                break Some(TurnOutcome::Failed(message));
            }
        }
    };

    drop(chunk_rx);

    let final_outcome = match outcome {
        Some(outcome) => {
            transport_guard.abort();
            Some(outcome)
        }
        None if terminal_emitted => {
            transport_guard.abort();
            None
        }
        None => {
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
                    None => Some(TurnOutcome::Cancelled),
                    Some(Ok(Ok(()))) => {
                        match close_open_messages(
                            &events,
                            &cancel,
                            &mut leftover_open,
                            &leftover_id,
                            &mut text_started,
                            &message_id,
                            &mut emitted_events,
                            max_events,
                        )
                        .await
                        {
                            CloseOutcome::ClosedAll => Some(TurnOutcome::Completed),
                            CloseOutcome::Cancelled => Some(TurnOutcome::Cancelled),
                            CloseOutcome::ChannelClosed => {
                                terminal_emitted = true;
                                None
                            }
                            CloseOutcome::EventLimitExceeded => Some(TurnOutcome::Failed(format!(
                                "harness event limit exceeded ({max_events} events)"
                            ))),
                        }
                    }
                    Some(Ok(Err(err))) => Some(TurnOutcome::Failed(err)),
                    Some(Err(join_err)) => Some(TurnOutcome::Failed(format!(
                        "model transport task failed: {join_err}"
                    ))),
                }
            } else {
                Some(TurnOutcome::Completed)
            }
        }
    };

    if !terminal_emitted && let Some(outcome) = final_outcome {
        let _ = events.send(HarnessEvent::Finished(outcome)).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn close_open_messages(
    events: &mpsc::Sender<HarnessEvent>,
    cancel: &CancellationToken,
    leftover_open: &mut bool,
    leftover_id: &str,
    text_started: &mut bool,
    message_id: &str,
    emitted: &mut usize,
    max_events: usize,
) -> CloseOutcome {
    if *leftover_open {
        let end = HarnessEvent::Leftover(Box::new(HarnessEvent::TextEnd {
            message_id: leftover_id.to_owned(),
        }));
        match send_non_terminal(events, cancel, end, emitted, max_events).await {
            SendOutcome::Sent => *leftover_open = false,
            SendOutcome::Cancelled => return CloseOutcome::Cancelled,
            SendOutcome::Closed => return CloseOutcome::ChannelClosed,
            SendOutcome::EventLimitExceeded => return CloseOutcome::EventLimitExceeded,
        }
    }
    if *text_started {
        let end = HarnessEvent::TextEnd {
            message_id: message_id.to_owned(),
        };
        match send_non_terminal(events, cancel, end, emitted, max_events).await {
            SendOutcome::Sent => *text_started = false,
            SendOutcome::Cancelled => return CloseOutcome::Cancelled,
            SendOutcome::Closed => return CloseOutcome::ChannelClosed,
            SendOutcome::EventLimitExceeded => return CloseOutcome::EventLimitExceeded,
        }
    }
    CloseOutcome::ClosedAll
}

async fn send_non_terminal(
    events: &mpsc::Sender<HarnessEvent>,
    cancel: &CancellationToken,
    event: HarnessEvent,
    emitted: &mut usize,
    max_events: usize,
) -> SendOutcome {
    if *emitted >= max_events {
        return SendOutcome::EventLimitExceeded;
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => SendOutcome::Cancelled,
        sent = events.send(event) => {
            if sent.is_ok() {
                *emitted += 1;
                SendOutcome::Sent
            } else {
                SendOutcome::Closed
            }
        }
    }
}
