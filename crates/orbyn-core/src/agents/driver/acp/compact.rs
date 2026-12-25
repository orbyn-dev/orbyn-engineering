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
use crate::agents::context_recovery::{
    UNSUPPORTED_COMPACT_MESSAGE, UNSUPPORTED_KIRO_COMPACT_MESSAGE,
};
use crate::agents::driver::pipes::{StderrTail, exit_message};
use crate::agents::driver::rpc::{Inbound, RpcClient};
use crate::agents::driver::{EngineEvent, EngineOutcome};
use crate::host::process::ManagedChild;

const COMPACT_COMMANDS_WAIT: Duration = Duration::from_millis(500);

/// Shared immutable handles for pre-compaction and Kiro native compaction helpers.
pub(super) struct CompactContext<'a> {
    pub(super) rpc: &'a RpcClient,
    pub(super) stderr: &'a StderrTail,
    pub(super) session: &'a str,
    pub(super) init: &'a Value,
    pub(super) family: &'a str,
    pub(super) events: &'a mpsc::Sender<EngineEvent>,
    pub(super) cancel: &'a CancellationToken,
}

/// Runs Kiro's native `/compact` extension or verifies that a non-Kiro ACP agent advertises
/// `compact` before the prompt step. Returns `true` when the caller should proceed to send the
/// `/compact` prompt, or `false` when compaction already finished or failed.
pub(super) async fn prepare_compact(
    ctx: &CompactContext<'_>,
    inbound: &mut mpsc::Receiver<Inbound>,
    child: &mut ManagedChild,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
) -> bool {
    if ctx.family == KIRO_ENGINE_ID {
        if !kiro_advertises_compact(ctx.init) {
            let outcome = if ctx.cancel.is_cancelled() {
                EngineOutcome::Cancelled
            } else {
                EngineOutcome::Failed(UNSUPPORTED_KIRO_COMPACT_MESSAGE.into())
            };
            let _ = ctx.events.send(EngineEvent::Finished(outcome)).await;
            return false;
        }
        run_kiro_compact(ctx, inbound, child).await;
        return false;
    }
    let mut available_commands = drain_available_commands(ctx, inbound, mapper, sent).await;
    if available_commands.is_none() {
        let deadline = tokio::time::Instant::now() + COMPACT_COMMANDS_WAIT;
        while available_commands.is_none() {
            tokio::select! {
                biased;
                () = ctx.cancel.cancelled() => {
                    for event in mapper.close() {
                        let _ = ctx.events.send(event).await;
                    }
                    let _ = ctx
                        .events
                        .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                        .await;
                    return false;
                }
                () = tokio::time::sleep_until(deadline) => break,
                message = inbound.recv() => {
                    match message {
                        Some(message) => {
                            if !handle_pre_compact_inbound(
                                ctx,
                                message,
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
                                let _ = ctx.events.send(event).await;
                            }
                            let outcome = if ctx.cancel.is_cancelled() {
                                EngineOutcome::Cancelled
                            } else {
                                let status =
                                    tokio::time::timeout(CANCEL_GRACE, child.wait()).await;
                                let status = status.ok().and_then(Result::ok);
                                EngineOutcome::Failed(exit_message(status, ctx.stderr).await)
                            };
                            let _ = ctx.events.send(EngineEvent::Finished(outcome)).await;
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
            let _ = ctx.events.send(event).await;
        }
        let outcome = if ctx.cancel.is_cancelled() {
            EngineOutcome::Cancelled
        } else {
            EngineOutcome::Failed(UNSUPPORTED_COMPACT_MESSAGE.into())
        };
        let _ = ctx.events.send(EngineEvent::Finished(outcome)).await;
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

async fn handle_pre_compact_inbound(
    ctx: &CompactContext<'_>,
    message: Inbound,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
    available_commands: &mut Option<HashSet<String>>,
) -> bool {
    match message {
        Inbound::Notification { method, params } => {
            if method == "session/update" && about_session(&params, ctx.session) {
                let update = params.get("update").unwrap_or(&Value::Null);
                for event in mapper.on_update(update) {
                    if let EngineEvent::Commands(ref cmds) = event {
                        *available_commands =
                            Some(cmds.iter().map(|(name, _)| name.clone()).collect());
                    }
                    if ctx.events.send(event).await.is_err() {
                        return false;
                    }
                    *sent += 1;
                }
            }
        }
        Inbound::Request { id, method, params } => {
            answer_request(ctx.rpc, ctx.events, ctx.cancel, None, id, method, params);
        }
    }
    true
}

async fn drain_available_commands(
    ctx: &CompactContext<'_>,
    inbound: &mut mpsc::Receiver<Inbound>,
    mapper: &mut UpdateMapper,
    sent: &mut usize,
) -> Option<HashSet<String>> {
    let mut available_commands = None;
    while let Ok(message) = inbound.try_recv() {
        if !handle_pre_compact_inbound(ctx, message, mapper, sent, &mut available_commands).await {
            break;
        }
    }
    available_commands
}

async fn handle_kiro_compact_inbound(
    ctx: &CompactContext<'_>,
    message: Inbound,
    mapper: &mut UpdateMapper,
    saw_compacted: &mut bool,
    saw_compaction_failed: &mut bool,
    stop_on_send_err: bool,
) -> bool {
    match message {
        Inbound::Notification { method, params } => {
            if method == "session/update" && about_session(&params, ctx.session) {
                let update = params.get("update").unwrap_or(&Value::Null);
                for event in mapper.on_update(update) {
                    if let EngineEvent::Agui(AgUiEvent::Custom { ref name, .. }) = event {
                        if name == "context.compacted" {
                            *saw_compacted = true;
                        } else if name == "context.compaction_failed" {
                            *saw_compaction_failed = true;
                        }
                    }
                    if ctx.events.send(event).await.is_err() && stop_on_send_err {
                        return false;
                    }
                }
            }
        }
        Inbound::Request { id, method, params } => {
            answer_request(ctx.rpc, ctx.events, ctx.cancel, None, id, method, params);
        }
    }
    true
}

async fn run_kiro_compact(
    ctx: &CompactContext<'_>,
    inbound: &mut mpsc::Receiver<Inbound>,
    child: &mut ManagedChild,
) {
    if ctx
        .events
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
    let compact_call = ctx.rpc.call(
        "_kiro/session/compact",
        json!({ "sessionId": ctx.session }),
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
            () = ctx.cancel.cancelled(), if !cancel_sent => {
                cancel_sent = true;
                let _ = ctx
                    .rpc
                    .notify("session/cancel", Some(json!({ "sessionId": ctx.session })))
                    .await;
            }
            () = tokio::time::sleep(CANCEL_GRACE), if cancel_sent => {
                break EngineOutcome::Cancelled;
            }
            message = inbound.recv() => {
                match message {
                    Some(message) => {
                        if !handle_kiro_compact_inbound(
                            ctx,
                            message,
                            &mut mapper,
                            &mut saw_compacted,
                            &mut saw_compaction_failed,
                            true,
                        )
                        .await
                        {
                            return;
                        }
                    }
                    None => {
                        if ctx.cancel.is_cancelled() {
                            break EngineOutcome::Cancelled;
                        }
                        let status = tokio::time::timeout(CANCEL_GRACE, child.wait()).await;
                        let status = status.ok().and_then(Result::ok);
                        break EngineOutcome::Failed(exit_message(status, ctx.stderr).await);
                    }
                }
            }
            result = &mut compact_call => {
                while let Ok(message) = inbound.try_recv() {
                    let _ = handle_kiro_compact_inbound(
                        ctx,
                        message,
                        &mut mapper,
                        &mut saw_compacted,
                        &mut saw_compaction_failed,
                        false,
                    )
                    .await;
                }
                break match result {
                    Ok(reply) if reply.get("success") == Some(&Value::Bool(true)) => {
                        if !saw_compacted && !saw_compaction_failed {
                            let _ = ctx
                                .events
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
        let _ = ctx.events.send(event).await;
    }
    let outcome = if ctx.cancel.is_cancelled() {
        EngineOutcome::Cancelled
    } else {
        outcome
    };
    let _ = ctx.events.send(EngineEvent::Finished(outcome)).await;
}
