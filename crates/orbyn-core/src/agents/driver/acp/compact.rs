use std::collections::HashSet;
use std::time::Duration;

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::events::UpdateMapper;
use super::permissions::answer_request;
use super::run::{about_session, error_outcome};
use super::{CANCEL_GRACE, KIRO_ENGINE_ID, PROMPT_TIMEOUT};
use crate::agents::driver::pipes::{StderrTail, exit_message};
use crate::agents::driver::rpc::{Inbound, RpcClient};
use crate::agents::driver::{EngineEvent, EngineOutcome};
use crate::host::process::ManagedChild;

const COMPACT_COMMANDS_WAIT: Duration = Duration::from_millis(500);

/// Runs Kiro's native `/compact` extension or verifies that a non-Kiro ACP agent advertises
/// `compact` before the prompt step. Returns `true` when the caller should proceed to send the
/// `/compact` prompt, or `false` when compaction already finished or failed.
#[allow(clippy::too_many_arguments)]
pub(super) async fn prepare_compact(
    rpc: &RpcClient,
    inbound: &mut mpsc::Receiver<Inbound>,
    child: &mut ManagedChild,
    stderr: &StderrTail,
    session: &str,
    init: &Value,
    family: &str,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
) -> bool {
    if family == KIRO_ENGINE_ID {
        if !kiro_advertises_compact(init) {
            let outcome = if cancel.is_cancelled() {
                EngineOutcome::Cancelled
            } else {
                EngineOutcome::Failed(
                    "This version of Kiro does not support /compact. Start a new thread to continue with a fresh context."
                        .into(),
                )
            };
            let _ = events.send(EngineEvent::Finished(outcome)).await;
            return false;
        }
        run_kiro_compact(rpc, inbound, child, stderr, session, events, cancel).await;
        return false;
    }
    let mut available_commands =
        drain_available_commands(rpc, inbound, session, events, cancel, mapper, sent).await;
    if available_commands.is_none() {
        let deadline = tokio::time::Instant::now() + COMPACT_COMMANDS_WAIT;
        while available_commands.is_none() {
            tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    for event in mapper.close() {
                        let _ = events.send(event).await;
                    }
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                        .await;
                    return false;
                }
                () = tokio::time::sleep_until(deadline) => break,
                message = inbound.recv() => {
                    match message {
                        Some(message) => {
                            if !handle_pre_compact_inbound(
                                rpc,
                                message,
                                session,
                                events,
                                cancel,
                                mapper,
                                sent,
                                &mut available_commands,
                            )
                            .await
                            {
                                return false;
                            }
                        }
                        None => {
                            for event in mapper.close() {
                                let _ = events.send(event).await;
                            }
                            let outcome = if cancel.is_cancelled() {
                                EngineOutcome::Cancelled
                            } else {
                                let status =
                                    tokio::time::timeout(CANCEL_GRACE, child.wait()).await;
                                let status = status.ok().and_then(Result::ok);
                                EngineOutcome::Failed(exit_message(status, stderr).await)
                            };
                            let _ = events.send(EngineEvent::Finished(outcome)).await;
                            return false;
                        }
                    }
                }
            }
        }
    }
    let supports_compact = available_commands
        .as_ref()
        .is_some_and(|cmds| cmds.contains("compact"));
    if !supports_compact {
        for event in mapper.close() {
            let _ = events.send(event).await;
        }
        let outcome = if cancel.is_cancelled() {
            EngineOutcome::Cancelled
        } else {
            EngineOutcome::Failed(
                "This provider does not support /compact. Start a new thread to continue with a fresh context."
                    .into(),
            )
        };
        let _ = events.send(EngineEvent::Finished(outcome)).await;
        return false;
    }
    true
}

fn kiro_advertises_compact(init: &Value) -> bool {
    init.pointer("/agentCapabilities/_meta/kiro/extensionMethods")
        .or_else(|| init.pointer("/_meta/kiro/extensionMethods"))
        .and_then(Value::as_array)
        .is_some_and(|methods| {
            methods
                .iter()
                .filter_map(Value::as_str)
                .any(|method| method == "_kiro/session/compact")
        })
}

#[allow(clippy::too_many_arguments)]
async fn handle_pre_compact_inbound(
    rpc: &RpcClient,
    message: Inbound,
    session: &str,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
    available_commands: &mut Option<HashSet<String>>,
) -> bool {
    match message {
        Inbound::Notification { method, params } => {
            if method == "session/update" && about_session(&params, session) {
                let update = params.get("update").unwrap_or(&Value::Null);
                for event in mapper.on_update(update) {
                    if let EngineEvent::Commands(ref cmds) = event {
                        *available_commands =
                            Some(cmds.iter().map(|(name, _)| name.clone()).collect());
                    }
                    if events.send(event).await.is_err() {
                        return false;
                    }
                    *sent += 1;
                }
            }
        }
        Inbound::Request { id, method, params } => {
            answer_request(rpc, events, cancel, None, id, method, params);
        }
    }
    true
}

async fn drain_available_commands(
    rpc: &RpcClient,
    inbound: &mut mpsc::Receiver<Inbound>,
    session: &str,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
) -> Option<HashSet<String>> {
    let mut available_commands = None;
    while let Ok(message) = inbound.try_recv() {
        if !handle_pre_compact_inbound(
            rpc,
            message,
            session,
            events,
            cancel,
            mapper,
            sent,
            &mut available_commands,
        )
        .await
        {
            break;
        }
    }
    available_commands
}

async fn run_kiro_compact(
    rpc: &RpcClient,
    inbound: &mut mpsc::Receiver<Inbound>,
    child: &mut ManagedChild,
    stderr: &StderrTail,
    session: &str,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
) {
    if events
        .send(
            AgUiEvent::Custom {
                name: "context.compacting".into(),
                value: json!({ "trigger": "manual" }),
            }
            .into(),
        )
        .await
        .is_err()
    {
        return;
    }
    let compact_call = rpc.call(
        "_kiro/session/compact",
        json!({ "sessionId": session }),
        PROMPT_TIMEOUT,
    );
    tokio::pin!(compact_call);
    let mut mapper = UpdateMapper::default();
    let mut cancel_sent = false;
    let mut saw_compacted = false;
    let mut saw_compaction_failed = false;
    let outcome = loop {
        tokio::select! {
            biased;
            () = cancel.cancelled(), if !cancel_sent => {
                cancel_sent = true;
                let _ = rpc
                    .notify("session/cancel", Some(json!({ "sessionId": session })))
                    .await;
            }
            () = tokio::time::sleep(CANCEL_GRACE), if cancel_sent => {
                break EngineOutcome::Cancelled;
            }
            message = inbound.recv() => {
                match message {
                    Some(Inbound::Notification { method, params }) => {
                        if method == "session/update" && about_session(&params, session) {
                            let update = params.get("update").unwrap_or(&Value::Null);
                            for event in mapper.on_update(update) {
                                if let EngineEvent::Agui(AgUiEvent::Custom { ref name, .. }) = event {
                                    if name == "context.compacted" {
                                        saw_compacted = true;
                                    } else if name == "context.compaction_failed" {
                                        saw_compaction_failed = true;
                                    }
                                }
                                if events.send(event).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    Some(Inbound::Request { id, method, params }) => {
                        answer_request(rpc, events, cancel, None, id, method, params);
                    }
                    None => {
                        if cancel.is_cancelled() {
                            break EngineOutcome::Cancelled;
                        }
                        let status = tokio::time::timeout(CANCEL_GRACE, child.wait()).await;
                        let status = status.ok().and_then(Result::ok);
                        break EngineOutcome::Failed(exit_message(status, stderr).await);
                    }
                }
            }
            result = &mut compact_call => {
                while let Ok(message) = inbound.try_recv() {
                    if let Inbound::Request { id, method, params } = message {
                        answer_request(rpc, events, cancel, None, id, method, params);
                        continue;
                    }
                    if let Inbound::Notification { method, params } = message
                        && method == "session/update"
                        && about_session(&params, session)
                    {
                        let update = params.get("update").unwrap_or(&Value::Null);
                        for event in mapper.on_update(update) {
                            if let EngineEvent::Agui(AgUiEvent::Custom { ref name, .. }) = event {
                                if name == "context.compacted" {
                                    saw_compacted = true;
                                } else if name == "context.compaction_failed" {
                                    saw_compaction_failed = true;
                                }
                            }
                            let _ = events.send(event).await;
                        }
                    }
                }
                break match result {
                    Ok(reply) if reply.get("success") == Some(&Value::Bool(true)) => {
                        if !saw_compacted && !saw_compaction_failed {
                            let _ = events
                                .send(
                                    AgUiEvent::Custom {
                                        name: "context.compacted".into(),
                                        value: json!({ "trigger": "manual" }),
                                    }
                                    .into(),
                                )
                                .await;
                        }
                        EngineOutcome::Completed
                    }
                    Ok(_) => EngineOutcome::Failed("Kiro could not compact the conversation.".into()),
                    Err(error) => error_outcome(&error),
                };
            }
        }
    };
    for event in mapper.close() {
        let _ = events.send(event).await;
    }
    let outcome = if cancel.is_cancelled() {
        EngineOutcome::Cancelled
    } else {
        outcome
    };
    let _ = events.send(EngineEvent::Finished(outcome)).await;
}
