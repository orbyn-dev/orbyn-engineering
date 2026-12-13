use std::time::Duration;

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::background::{Background, FOLLOW_UP_GRACE, idle_limit, limit};
use super::events::{TurnMapper, parse_goal};
use super::protocol::{answer_request, is_invalid_encrypted_content, is_missing_thread, read_app};
use super::sandbox::{
    CONNECTOR_NOTE, approval_policy, collaboration_mode, sandbox_policy, thread_config, tier_param,
};
use super::{CALL_TIMEOUT, INTERRUPT_GRACE, TOOLS_LIMIT};
use crate::agents::driver::pipes::{EngineProcess, exit_message};
use crate::agents::driver::rpc::{Inbound, RpcClient};
use crate::agents::driver::{
    EngineEvent, EngineOutcome, GoalAction, RunKind, RunSpec, SteerMessage,
};
use crate::error::{CoreError, Result};

const SESSION_BUSY_PREFIX: &str = "Codex session busy: ";

pub(super) async fn run_protocol(
    mut process: EngineProcess,
    spec: RunSpec,
    sandbox: String,
    events: mpsc::Sender<EngineEvent>,
    mut steering: mpsc::UnboundedReceiver<SteerMessage>,
    cancel: CancellationToken,
) {
    let (rpc, mut inbound) = RpcClient::start(process.stdin, process.stdout, false);
    let opened = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(CoreError::RunClosed),
        result = open_turn(&rpc, &spec, &sandbox, &events) => result,
    };
    let (session, mut turn_id) = match opened {
        Ok(ids) => ids,
        Err(error) => {
            let outcome = if cancel.is_cancelled() {
                EngineOutcome::Cancelled
            } else if matches!(error, CoreError::SessionLost)
                || (spec.resume.is_some() && is_invalid_encrypted_content(&error.to_string()))
            {
                EngineOutcome::SessionLost
            } else if matches!(&error, CoreError::EngineUnavailable(message) if message.starts_with(SESSION_BUSY_PREFIX))
            {
                // A rejected resume is decisive. The child may exit before its status
                // is collected, but that must not hide this actionable failure.
                EngineOutcome::Failed(crate::agents::driver::diagnostics::outward(
                    &error.to_string(),
                ))
            } else {
                let status = tokio::time::timeout(EXIT_WAIT, process.child.wait()).await;
                let exited = status.ok().and_then(Result::ok);
                match exited {
                    Some(status) => {
                        exit_outcome(Some(status), &process.stderr, spec.resume.is_some()).await
                    }
                    None => EngineOutcome::Failed(crate::agents::driver::diagnostics::outward(
                        &error.to_string(),
                    )),
                }
            };
            process.child.terminate();
            let _ = tokio::time::timeout(INTERRUPT_GRACE, process.child.wait()).await;
            let _ = events.send(EngineEvent::Finished(outcome)).await;
            return;
        }
    };
    if let Some(turn) = &turn_id {
        let _ = events.send(EngineEvent::Turn(turn.clone())).await;
    }
    let mut mapper = TurnMapper::new(session.clone()).with_resumed(spec.resume.is_some());
    if let Some(turn) = &turn_id {
        mapper.set_turn(turn);
    }
    let mut interrupted_at: Option<tokio::time::Instant> = None;
    // The parent's completed turn is held while a sub-agent it started still runs.
    let mut background = Background::new(&session);
    let mut held: Option<EngineOutcome> = None;
    let mut limit_at: Option<tokio::time::Instant> = None;
    let mut idle_at: Option<tokio::time::Instant> = None;
    let mut settle_at: Option<tokio::time::Instant> = None;
    let mut reason = "run ended";
    let outcome = loop {
        let deadline = interrupted_at.map(|at| at + INTERRUPT_GRACE);
        tokio::select! {
            biased;
            () = cancel.cancelled(), if interrupted_at.is_none() => {
                if held.is_some() {
                    // The parent's turn is over; there is nothing left to interrupt.
                    reason = "cancelled";
                    break EngineOutcome::Cancelled;
                }
                interrupted_at = Some(tokio::time::Instant::now());
                if let Some(turn) = &turn_id {
                    let rpc = rpc.clone();
                    let params = json!({ "threadId": session, "turnId": turn });
                    tokio::spawn(async move {
                        let _ = rpc.call("turn/interrupt", params, INTERRUPT_GRACE).await;
                    });
                }
            }
            () = sleep_until(deadline), if deadline.is_some() => break EngineOutcome::Cancelled,
            () = sleep_until(limit_at), if limit_at.is_some() => {
                reason = "limit";
                break held.take().unwrap_or(EngineOutcome::Completed);
            }
            () = sleep_until(idle_at), if idle_at.is_some() => {
                reason = "idle";
                break held.take().unwrap_or(EngineOutcome::Completed);
            }
            () = sleep_until(settle_at), if settle_at.is_some() => {
                break held.take().unwrap_or(EngineOutcome::Completed);
            }
            Some(steer) = steering.recv() => {
                if held.is_some() {
                    // The parent's turn is over, so there is none to steer. The
                    // message ends the hold and is requeued as the next turn.
                    reason = "new message";
                    let _ = events.send(EngineEvent::SteerFailed(steer)).await;
                    break held.take().unwrap_or(EngineOutcome::Completed);
                }
                if let Some(turn) = &turn_id {
                    let rpc = rpc.clone();
                    let text = steer.prompt.clone();
                    let params = json!({
                        "threadId": session,
                        "expectedTurnId": turn,
                        "input": [{ "type": "text", "text": text, "text_elements": [] }],
                    });
                    let refused = events.clone();
                    tokio::spawn(async move {
                        if let Err(error) = rpc.call("turn/steer", params, CALL_TIMEOUT).await {
                            tracing::debug!(%error, "could not steer the run");
                            let _ = refused.send(EngineEvent::SteerFailed(steer)).await;
                        }
                    });
                }
            }
            message = inbound.recv() => {
                let Some(message) = message else {
                    if interrupted_at.is_some() {
                        break EngineOutcome::Cancelled;
                    }
                    let status = tokio::time::timeout(EXIT_WAIT, process.child.wait()).await;
                    let status = status.ok().and_then(Result::ok);
                    reason = "engine exited";
                    // The parent had answered; only its background work went with the
                    // process, whatever the exit status.
                    if let Some(outcome) = held.take() {
                        break outcome;
                    }
                    break exit_outcome(status, &process.stderr, spec.resume.is_some()).await;
                };
                match message {
                    Inbound::Notification { method, params } => {
                        if method == "turn/started"
                            && turn_id.is_none()
                            && let Some(id) = started_turn(&session, &params)
                        {
                            turn_id = Some(id.clone());
                            mapper.set_turn(&id);
                            if events.send(EngineEvent::Turn(id)).await.is_err() {
                                return;
                            }
                        }
                        background.observe(&method, &params, turn_id.as_deref());
                        if held.is_some() && background.involves(&params) {
                            idle_at = Some(tokio::time::Instant::now() + idle_limit());
                        }
                        let step = mapper.on_notification(&method, &params);
                        for event in step.events {
                            if events.send(event).await.is_err() {
                                return;
                            }
                        }
                        if method == "item/completed"
                            && let Some(app) = read_app(&rpc, &session, &params).await
                            && events.send(EngineEvent::McpApp(app)).await.is_err()
                        {
                            return;
                        }
                        if let Some(outcome) = step.outcome {
                            if held.is_none()
                                && matches!(outcome, EngineOutcome::Completed)
                                && background.running()
                            {
                                held = Some(outcome);
                                limit_at = Some(tokio::time::Instant::now() + limit());
                                idle_at = Some(tokio::time::Instant::now() + idle_limit());
                            } else {
                                reason = "turn ended";
                                break outcome;
                            }
                        }
                        if held.is_some() {
                            if background.running() || background.follow_up_open() {
                                settle_at = None;
                            } else if background.followed() {
                                break held.take().unwrap_or(EngineOutcome::Completed);
                            } else if settle_at.is_none() {
                                // The agent's result usually starts a turn of its own.
                                settle_at = Some(tokio::time::Instant::now() + FOLLOW_UP_GRACE);
                            }
                        }
                    }
                    Inbound::Request { id, method, params } => {
                        answer_request(&rpc, &events, &mapper, id, method, params);
                    }
                }
            }
        }
    };
    let why = if cancel.is_cancelled() {
        "cancelled"
    } else {
        reason
    };
    // Sub-agents die with the engine process: say so rather than drop them silently.
    for agent in background.stopped() {
        let stopped = AgUiEvent::Custom {
            name: "background.stopped".into(),
            value: json!({
                "taskId": agent.id,
                "taskType": "codex_subagent",
                "description": agent.label,
                "reason": why,
            }),
        };
        let _ = events.send(stopped.into()).await;
    }
    for event in mapper.close_open() {
        let _ = events.send(event).await;
    }
    let outcome = if cancel.is_cancelled() {
        EngineOutcome::Cancelled
    } else {
        outcome
    };
    process.child.terminate();
    let _ = tokio::time::timeout(INTERRUPT_GRACE, process.child.wait()).await;
    let _ = events.send(EngineEvent::Finished(outcome)).await;
}

/// The turn id of a `turn/started` on this thread. Another thread's turn
/// (a sub-agent's) is never this run's.
pub(super) fn started_turn(session: &str, params: &Value) -> Option<String> {
    let theirs = params.get("threadId").and_then(Value::as_str);
    if theirs.is_some_and(|thread| thread != session) {
        return None;
    }
    params
        .pointer("/turn/id")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

const EXIT_WAIT: Duration = Duration::from_secs(2);

pub(super) async fn exit_outcome(
    status: Option<std::process::ExitStatus>,
    stderr: &crate::agents::driver::pipes::StderrTail,
    resumed: bool,
) -> EngineOutcome {
    if resumed {
        stderr.drained().await;
        if is_invalid_encrypted_content(&stderr.text()) {
            return EngineOutcome::SessionLost;
        }
    }
    EngineOutcome::Failed(exit_message(status, stderr).await)
}

async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// The `thread/start` or `thread/resume` parameters. A confined worker starts with Codex's
/// own sandbox off: a Seatbelt profile cannot start inside Orbyn's, so Orbyn's profile is the
/// confinement. The saved approval policy is kept, so approvals still reach Orbyn's gate.
pub(super) fn thread_params(spec: &RunSpec, sandbox: &str) -> Value {
    let mut params = json!({
        "cwd": spec.checkout,
        "approvalPolicy": approval_policy(spec.mode),
        "sandbox": sandbox_mode(spec, sandbox),
        "config": thread_config(spec),
    });
    // The note stands without a context too: the connectors are there either way.
    params["developerInstructions"] = json!(if spec.context.is_empty() {
        CONNECTOR_NOTE.to_owned()
    } else {
        format!("{}\n{CONNECTOR_NOTE}", spec.context)
    });
    if let Some(model) = &spec.model {
        params["model"] = json!(model);
    }
    if let Some(tier) = tier_param(spec) {
        params["serviceTier"] = tier;
    }
    params
}

/// The `turn/start` parameters, with the same rule for Codex's own sandbox.
pub(super) fn turn_params(
    spec: &RunSpec,
    sandbox: &str,
    session: &str,
    thread: &Value,
) -> Result<Value> {
    let text = match &spec.kind {
        RunKind::Goal(GoalAction::Resume) => "Continue working toward the goal.",
        // In the user's message, the context often led the model to answer that it
        // had no tools. It goes in the thread's instructions instead.
        _ => spec.user_prompt.as_str(),
    };
    let mut params = json!({
        "threadId": session,
        "input": [{ "type": "text", "text": text, "text_elements": [] }],
        "cwd": spec.checkout,
        "sandboxPolicy": sandbox_policy(sandbox_mode(spec, sandbox), &spec.checkout, spec.mode),
        "approvalPolicy": approval_policy(spec.mode),
        "model": spec.model,
        "effort": spec.effort,
        "collaborationMode": collaboration_mode(spec, thread)?,
    });
    if let Some(tier) = tier_param(spec) {
        params["serviceTier"] = tier;
    }
    // Codex enforces the schema on this turn's final message itself (M20).
    if let Some(schema) = &spec.result_schema {
        params["outputSchema"] = schema.clone();
    }
    Ok(params)
}

/// Codex's own sandbox: off for a confined worker, where Orbyn's profile is the restriction.
fn sandbox_mode<'a>(spec: &RunSpec, sandbox: &'a str) -> &'a str {
    if spec.confine.is_some() {
        "danger-full-access"
    } else {
        sandbox
    }
}

const RESUME_WRITER_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
];

/// Only retry an explicit rejection before turn/start. The outer select in
/// run_protocol cancels both the RPC and the wait between attempts.
async fn resume_with_writer_retry<F, Fut>(
    session: &str,
    delays: &[Duration],
    mut resume: F,
) -> Result<Value>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let conflict = format!("thread {session} already has an active writer");
    let mut waits = delays.iter();
    loop {
        match resume().await {
            Err(CoreError::EngineUnavailable(message))
                if !session.is_empty() && message == conflict =>
            {
                tracing::debug!("Codex session resume rejected because a writer is active");
                let Some(delay) = waits.next() else {
                    return Err(CoreError::EngineUnavailable(
                        "Codex session busy: This conversation is still in use by another writer. Wait for it to finish, then retry your message.".into(),
                    ));
                };
                tokio::time::sleep(*delay).await;
            }
            other => return other,
        }
    }
}

/// Runs the handshake and starts the turn. Returns the Codex thread id and the
/// turn id when the response has already carried it.
async fn open_turn(
    rpc: &RpcClient,
    spec: &RunSpec,
    sandbox: &str,
    events: &mpsc::Sender<EngineEvent>,
) -> Result<(String, Option<String>)> {
    rpc.call(
        "initialize",
        json!({
            "clientInfo": {
                "name": "orbyn",
                "title": "Orbyn Engineering",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "capabilities": { "experimentalApi": true },
        }),
        CALL_TIMEOUT,
    )
    .await?;
    rpc.notify("initialized", None).await?;
    // Said on every resume too: a saved session keeps the policy it last had, so
    // leaving full access has to be stated to take effect.
    // At the library, the model often answers that it has no file tools. Starting
    // here loads the checkout's `.codex` config, which folder trust already gates.
    let mut params = thread_params(spec, sandbox);
    // `RunManager` rotates Codex sessions when the resolved model changes so encrypted
    // reasoning items are not replayed across incompatible models.
    let thread = match &spec.resume {
        Some(session) => {
            params["threadId"] = json!(session);
            match resume_with_writer_retry(session, &RESUME_WRITER_RETRY_DELAYS, || {
                rpc.call("thread/resume", params.clone(), CALL_TIMEOUT)
            })
            .await
            {
                Ok(thread) => thread,
                Err(error)
                    if is_missing_thread(&error.to_string())
                        || is_invalid_encrypted_content(&error.to_string()) =>
                {
                    return Err(CoreError::SessionLost);
                }
                Err(error) => return Err(error),
            }
        }
        None => rpc.call("thread/start", params, CALL_TIMEOUT).await?,
    };
    let session = thread
        .pointer("/thread/id")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::EngineUnavailable("Codex returned no thread id.".into()))?
        .to_owned();
    let _ = events.send(EngineEvent::Session(session.clone())).await;
    match &spec.kind {
        RunKind::Compact => {
            rpc.call(
                "thread/compact/start",
                json!({ "threadId": session }),
                CALL_TIMEOUT,
            )
            .await?;
            return Ok((session, None));
        }
        RunKind::Goal(action) => {
            let (method, params) = match action {
                GoalAction::Set(objective) => (
                    "thread/goal/set",
                    json!({ "threadId": session, "objective": objective, "status": "active" }),
                ),
                GoalAction::Clear => ("thread/goal/clear", json!({ "threadId": session })),
                GoalAction::Pause => (
                    "thread/goal/set",
                    json!({ "threadId": session, "status": "paused" }),
                ),
                GoalAction::Resume => (
                    "thread/goal/set",
                    json!({ "threadId": session, "status": "active" }),
                ),
            };
            let reply = rpc.call(method, params, CALL_TIMEOUT).await?;
            // The reply carries the goal; a notification could arrive after the
            // run has already stopped listening.
            let goal = reply.get("goal").filter(|goal| !goal.is_null());
            let _ = events.send(EngineEvent::Goal(goal.map(parse_goal))).await;
            if matches!(action, GoalAction::Clear | GoalAction::Pause) {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
                return Ok((session, None));
            }
        }
        RunKind::Turn => {}
    }
    // Older versions lack this method; a run goes ahead either way. A wait that ended in an error or
    // ran out of time is logged, so a first turn that reaches the model before its tools can be told
    // apart from one that did not.
    if let Err(error) = rpc
        .call("mcpServerStatus/list", json!({}), TOOLS_LIMIT)
        .await
    {
        tracing::warn!(%error, "the tool status list did not answer before the turn started");
    }
    let params = turn_params(spec, sandbox, &session, &thread)?;
    let turn = rpc.call("turn/start", params, CALL_TIMEOUT).await?;
    let turn_id = turn
        .pointer("/turn/id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok((session, turn_id))
}

#[cfg(test)]
mod writer_retry_tests {
    use super::*;

    const SESSION: &str = "12345678-1234-1234-1234-123456789abc";

    fn busy() -> CoreError {
        CoreError::EngineUnavailable(format!("thread {SESSION} already has an active writer"))
    }

    #[tokio::test]
    async fn transient_writer_conflict_retries_and_returns_same_thread() {
        let mut attempts = 0;
        let value = resume_with_writer_retry(SESSION, &[Duration::ZERO; 2], || {
            attempts += 1;
            std::future::ready(if attempts < 3 {
                Err(busy())
            } else {
                Ok(json!({ "thread": { "id": SESSION } }))
            })
        })
        .await
        .unwrap();
        assert_eq!(attempts, 3);
        assert_eq!(
            value.pointer("/thread/id").and_then(Value::as_str),
            Some(SESSION)
        );
    }

    #[tokio::test]
    async fn persistent_writer_conflict_is_bounded_and_actionable() {
        let mut attempts = 0;
        let error = resume_with_writer_retry(SESSION, &[Duration::ZERO; 3], || {
            attempts += 1;
            std::future::ready(Err(busy()))
        })
        .await
        .unwrap_err();
        assert_eq!(attempts, 4);
        let message = error.to_string();
        assert!(message.starts_with("Codex session busy: "));
        assert!(
            crate::agents::driver::diagnostics::outward(&message).starts_with(SESSION_BUSY_PREFIX)
        );
        assert!(message.contains("Wait"));
        assert!(message.contains("retry"));
    }

    #[tokio::test]
    async fn unrelated_errors_are_returned_without_retry() {
        for message in [
            "thread another-thread already has an active writer",
            "connection closed",
            "thread not found",
            "invalid encrypted content",
        ] {
            let mut attempts = 0;
            let error = resume_with_writer_retry(SESSION, &[Duration::ZERO], || {
                attempts += 1;
                std::future::ready(Err(CoreError::EngineUnavailable(message.into())))
            })
            .await
            .unwrap_err();
            assert_eq!(attempts, 1);
            assert_eq!(error.to_string(), message);
        }
    }

    #[tokio::test]
    async fn cancellation_stops_a_pending_resume() {
        let cancel = CancellationToken::new();
        let mut attempts = 0;
        tokio::select! {
            biased;
            () = cancel.cancelled() => {}
            _ = resume_with_writer_retry(SESSION, &RESUME_WRITER_RETRY_DELAYS, || {
                attempts += 1;
                cancel.cancel();
                std::future::ready(Err(busy()))
            }) => panic!("resume should have been cancelled"),
        }
        assert_eq!(attempts, 1);
    }
}
