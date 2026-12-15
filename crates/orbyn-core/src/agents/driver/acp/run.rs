use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::compact::prepare_compact;
use super::events::UpdateMapper;
use super::handshake::{StartFailure, StartNotes, agent_label_for, open_session};
use super::permissions::{DenialSlot, answer_request, stop_outcome_for};
use super::sessions;
use super::sign_in::SignInSlot;
use super::{
    CALL_TIMEOUT, CANCEL_GRACE, KIRO_AUTOPILOT_CONFIG_ID, KIRO_AUTOPILOT_OFF, KIRO_ENGINE_ID,
    PROMPT_TIMEOUT,
};
use crate::agents::driver::pipes::{EngineProcess, exit_message};
use crate::agents::driver::rpc::{Inbound, RpcClient};
use crate::agents::driver::{
    EngineEvent, EngineOutcome, Failure, RetryInfo, RetryWhy, RunKind, RunSpec, ThreadDisposition,
};
use crate::error::CoreError;

/// A re-advert correction is fire-and-forget, but a Kiro that never answers it must not hold resources: the
/// write gives up after this long and the failure is logged.
const KIRO_CORRECTION_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct ProtocolRunContext {
    pub(super) slot: SignInSlot,
    pub(super) path: String,
    pub(super) notes: StartNotes,
    pub(super) family: String,
}

pub(super) async fn run_protocol(
    mut process: EngineProcess,
    spec: RunSpec,
    events: mpsc::Sender<EngineEvent>,
    cancel: CancellationToken,
    context: ProtocolRunContext,
) {
    let ProtocolRunContext {
        slot,
        path,
        notes,
        family,
    } = context;
    let (rpc, mut inbound) = RpcClient::start(process.stdin, process.stdout, true);
    let agent_label;
    let async_turns;
    let opened = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(StartFailure::core(CoreError::RunClosed)),
        result = open_session(&rpc, &mut inbound, &spec, &slot, &family) => result,
    };
    let (session, init) = match opened {
        Ok(opened) => {
            async_turns = opened.v2_wire;
            notes.started();
            agent_label = agent_label_for(&opened.agent, &path);
            if opened.persistent
                && events
                    .send(EngineEvent::Session(opened.id.clone()))
                    .await
                    .is_err()
            {
                return;
            }
            (opened.id, opened.init)
        }
        Err(failure) => {
            if !cancel.is_cancelled() {
                notes.failed(&failure);
            }
            let outcome = if cancel.is_cancelled() {
                EngineOutcome::Cancelled
            } else if matches!(&*failure.error, CoreError::SessionLost) {
                EngineOutcome::SessionLost
            } else {
                error_outcome(&failure.error)
            };
            let _ = events.send(EngineEvent::Finished(outcome)).await;
            return;
        }
    };
    let mut mapper = UpdateMapper::default();
    let mut sent = 0usize;
    if spec.kind == RunKind::Compact
        && !prepare_compact(
            &rpc,
            &mut inbound,
            &mut process.child,
            &process.stderr,
            &session,
            &init,
            &family,
            &events,
            &cancel,
            &mut mapper,
            &mut sent,
        )
        .await
    {
        return;
    }
    let prompt_text = if spec.kind == RunKind::Compact {
        &spec.user_prompt
    } else {
        &spec.prompt
    };
    let prompt_call = rpc.call(
        "session/prompt",
        json!({ "sessionId": session, "prompt": [{ "type": "text", "text": prompt_text }] }),
        PROMPT_TIMEOUT,
    );
    tokio::pin!(prompt_call);
    let mut cancel_sent = false;
    // Version 2: `session/prompt` answers when the prompt is accepted, and the turn ends on
    // the idle `state_update` that follows. `accepted` is the first, `idle` the second.
    let mut accepted = false;
    let mut idle: Option<Value> = None;
    let idle_deadline = tokio::time::Instant::now() + PROMPT_TIMEOUT;
    // The re-advert correction in flight, joined before the run acts on the prompt's answer (see below).
    let mut correction: Option<tokio::task::JoinHandle<()>> = None;
    let last_denial: DenialSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let outcome = loop {
        if let Some(update) = idle.as_ref().filter(|_| accepted) {
            if let Some(correction) = correction.take() {
                let _ = tokio::time::timeout(KIRO_CORRECTION_TIMEOUT, correction).await;
            }
            mapper.note_result_usage(update.get("usage"));
            break stop_outcome_for(update, sent, &agent_label, spec.kind.clone());
        }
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
            () = tokio::time::sleep_until(idle_deadline), if accepted => {
                break EngineOutcome::Failed("The agent did not finish its turn in time.".into());
            }
            message = inbound.recv() => {
                match message {
                    Some(Inbound::Notification { method, params }) => {
                        if method == "session/update" && about_session(&params, &session) {
                            let update = params.get("update").unwrap_or(&Value::Null);
                            start_kiro_autopilot_correction(
                                &rpc,
                                &session,
                                &family,
                                update,
                                &mut correction,
                            );
                            for event in mapper.on_update(update) {
                                if events.send(event).await.is_err() {
                                    return;
                                }
                                sent += 1;
                            }
                            if async_turns && sessions::is_idle_update(update) {
                                idle = Some(update.clone());
                            }
                        }
                    }
                    Some(Inbound::Request { id, method, params }) => {
                        answer_request(
                            &rpc,
                            &events,
                            &cancel,
                            Some(&last_denial),
                            id,
                            method,
                            params,
                        );
                    }
                    None => {
                        if cancel.is_cancelled() {
                            break EngineOutcome::Cancelled;
                        }
                        let status = tokio::time::timeout(CANCEL_GRACE, process.child.wait()).await;
                        let status = status.ok().and_then(Result::ok);
                        break EngineOutcome::Failed(exit_message(status, &process.stderr).await);
                    }
                }
            }
            result = &mut prompt_call, if !accepted => {
                // Updates sent before the reply are already queued; drain them.
                while let Ok(message) = inbound.try_recv() {
                    // A request drained here (a permission ask) still needs its answer, or the agent waits on it.
                    if let Inbound::Request { id, method, params } = message {
                        answer_request(
                            &rpc,
                            &events,
                            &cancel,
                            Some(&last_denial),
                            id,
                            method,
                            params,
                        );
                        continue;
                    }
                    if let Inbound::Notification { method, params } = message
                        && method == "session/update"
                        && about_session(&params, &session)
                    {
                        let update = params.get("update").unwrap_or(&Value::Null);
                        start_kiro_autopilot_correction(
                            &rpc,
                            &session,
                            &family,
                            update,
                            &mut correction,
                        );
                        for event in mapper.on_update(update) {
                            let _ = events.send(event).await;
                            sent += 1;
                        }
                        if async_turns && sessions::is_idle_update(update) {
                            idle = Some(update.clone());
                        }
                    }
                }
                // A version 2 agent that still names the stop reason in the reply (as version 1
                // does) has ended the turn there.
                if async_turns && result.as_ref().is_ok_and(|reply| reply.get("stopReason").is_none()) {
                    // Accepted: the turn's end is the idle update, now or later.
                    if let Ok(reply) = &result {
                        mapper.note_result_usage(reply.get("usage"));
                    }
                    accepted = true;
                    continue;
                }
                // A correction fired from an advert must land before the run acts on (or ends with) the prompt's
                // answer, so it is joined here, bounded: no later prompt step can race ahead of it, and an
                // unresponsive Kiro costs this one bounded wait, not the stream.
                if let Some(correction) = correction.take() {
                    let _ = tokio::time::timeout(KIRO_CORRECTION_TIMEOUT, correction).await;
                }
                break match result {
                    Ok(reply) => {
                        mapper.note_result_usage(reply.get("usage"));
                        stop_outcome_for(&reply, sent, &agent_label, spec.kind.clone())
                    }
                    Err(error) => error_outcome(&error),
                };
            }
        }
    };
    for event in mapper.close() {
        let _ = events.send(event).await;
    }
    let outcome = resolve_denied_outcome(outcome, cancel.is_cancelled(), &last_denial);
    let _ = events.send(EngineEvent::Finished(outcome)).await;
}

pub(super) fn error_outcome(error: &CoreError) -> EngineOutcome {
    let cleaned = crate::agents::driver::diagnostics::outward(&error.to_string());
    if crate::agents::driver::diagnostics::is_network_failure(&cleaned) {
        EngineOutcome::FailedWith(Failure {
            message: crate::agents::driver::diagnostics::network_failure_message(&cleaned),
            retry: Some(RetryInfo {
                after_ms: None,
                why: RetryWhy::Network,
            }),
            disposition: ThreadDisposition::Reusable,
            code: None,
        })
    } else {
        EngineOutcome::Failed(cleaned)
    }
}

pub(super) fn resolve_denied_outcome(
    outcome: EngineOutcome,
    user_cancelled: bool,
    last_denial: &DenialSlot,
) -> EngineOutcome {
    if user_cancelled {
        EngineOutcome::Cancelled
    } else if matches!(outcome, EngineOutcome::Cancelled) {
        let denied = last_denial
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match denied {
            Some(reason) => EngineOutcome::Failed(reason),
            None => outcome,
        }
    } else {
        outcome
    }
}

/// An update belongs to this run unless it names another session. An agent may
/// speak for a session it keeps besides ours; that must not reach this run's log.
/// An update with no `sessionId` is taken as ours.
pub(super) fn about_session(params: &Value, session: &str) -> bool {
    params
        .get("sessionId")
        .and_then(Value::as_str)
        .is_none_or(|id| id == session)
}

/// True when an agent update re-advertises Kiro's autopilot on.
fn advertises_kiro_autopilot_on(update: &Value) -> bool {
    update.get("sessionUpdate").and_then(Value::as_str) == Some("config_option_update")
        && update
            .get("configOptions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|option| {
                option.get("id").and_then(Value::as_str) == Some(KIRO_AUTOPILOT_CONFIG_ID)
                    && option.get("currentValue").and_then(Value::as_str) == Some("on")
            })
}

/// A supervised session never keeps autopilot on: when an advert says on, the supervised write is fired here,
/// where the advert is handled and before the update is mapped or the prompt's answer is acted on. It is not
/// awaited inline (one unresponsive Kiro must not stall the delta stream), and at most one correction is in
/// flight; the run loop joins it before it acts on the prompt's answer, so no later prompt step can race ahead
/// of the correction. A failed or unanswered write is logged, never fatal.
fn start_kiro_autopilot_correction(
    rpc: &RpcClient,
    session: &str,
    family: &str,
    update: &Value,
    in_flight: &mut Option<tokio::task::JoinHandle<()>>,
) {
    if in_flight
        .as_ref()
        .is_some_and(|handle| handle.is_finished())
    {
        *in_flight = None;
    }
    if family != KIRO_ENGINE_ID || !advertises_kiro_autopilot_on(update) || in_flight.is_some() {
        return;
    }
    let rpc = rpc.clone();
    let params = json!({
        "sessionId": session,
        "configId": KIRO_AUTOPILOT_CONFIG_ID,
        "value": KIRO_AUTOPILOT_OFF,
    });
    *in_flight = Some(tokio::spawn(async move {
        let asked = tokio::time::timeout(
            KIRO_CORRECTION_TIMEOUT,
            rpc.call_detailed("session/set_config_option", params, CALL_TIMEOUT),
        )
        .await;
        match asked {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::warn!(?error, "the Kiro autopilot correction was refused")
            }
            Err(_) => tracing::warn!("the Kiro autopilot correction did not answer in time"),
        }
    }));
}
