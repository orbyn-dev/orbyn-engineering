use std::time::Duration;

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::audio::{build_turn_input, developer_instructions};
use super::background::{Background, FOLLOW_UP_GRACE, idle_limit, limit};
use super::events::{TurnMapper, parse_goal};
use super::protocol::{
    answer_request, format_async_question_steer, is_invalid_encrypted_content, is_missing_thread,
    read_app,
};
use super::sandbox::{
    CONNECTOR_NOTE, approval_policy, approvals_reviewer, collaboration_mode, cyber_access_param,
    sandbox_policy, thread_config, tier_param,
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
            let outcome =
                open_error_outcome(&mut process.child, &process.stderr, &spec, &cancel, error)
                    .await;
            stop_child(&mut process.child).await;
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
    let (async_steer_tx, mut async_steer_rx) = mpsc::unbounded_channel::<String>();
    let (mut interrupted_at, mut background, mut held, mut held_bg) =
        (None, Background::new(&session), None, false);
    let (mut limit_at, mut idle_at, mut settle_at) = (None, None, None);
    let mut reason = "run ended";
    let outcome = loop {
        let deadline = interrupted_at.map(|at| at + INTERRUPT_GRACE);
        let hold_due = [
            limit_at.map(|t| (t, "limit")),
            idle_at.map(|t| (t, "idle")),
            settle_at.map(|t| (t, reason)),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|(t, _)| *t);
        tokio::select! {
            biased;
            () = cancel.cancelled(), if interrupted_at.is_none() => {
                if held.is_some() {
                    reason = "cancelled";
                    break EngineOutcome::Cancelled;
                }
                interrupted_at = Some(tokio::time::Instant::now());
                if let Some(turn) = &turn_id {
                    let (rpc, params) = (rpc.clone(), json!({ "threadId": session, "turnId": turn }));
                    tokio::spawn(async move { let _ = rpc.call("turn/interrupt", params, INTERRUPT_GRACE).await; });
                }
            }
            () = sleep_until(deadline), if deadline.is_some() => break EngineOutcome::Cancelled,
            () = sleep_until(hold_due.map(|(t, _)| t)), if hold_due.is_some() => {
                if let Some((_, why)) = hold_due { reason = why; }
                break held.take().unwrap_or(EngineOutcome::Completed);
            }
            Some(answer_text) = async_steer_rx.recv(), if held.is_none() && turn_id.is_some() => {
                if let Some(turn) = &turn_id {
                    steer_turn(rpc.clone(), session.clone(), turn.clone(), answer_text, None);
                }
            }
            Some(steer) = steering.recv() => {
                if held.is_some() {
                    reason = "new message";
                    let _ = events.send(EngineEvent::SteerFailed(steer)).await;
                    break held.take().unwrap_or(EngineOutcome::Completed);
                }
                if let Some(turn) = &turn_id {
                    let text = steer.prompt.clone();
                    steer_turn(rpc.clone(), session.clone(), turn.clone(), text, Some((steer, events.clone())));
                } else {
                    let _ = events.send(EngineEvent::SteerFailed(steer)).await;
                }
            }
            message = inbound.recv() => {
                let Some(message) = message else {
                    if interrupted_at.is_some() {
                        break EngineOutcome::Cancelled;
                    }
                    let status = tokio::time::timeout(EXIT_WAIT, process.child.wait()).await.ok().and_then(Result::ok);
                    reason = "engine exited";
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
                        if let Some(questions) = step.async_questions {
                            spawn_async_question(&events, &async_steer_tx, questions);
                        }
                        if method == "item/completed"
                            && let Some(app) = read_app(&rpc, &session, &params).await
                            && events.send(EngineEvent::McpApp(app)).await.is_err()
                        {
                            return;
                        }
                        if let Some(outcome) = step.outcome {
                            for event in mapper.terminalize_turn_tools(false) {
                                if events.send(event).await.is_err() {
                                    return;
                                }
                            }
                            if held.is_none()
                                && matches!(outcome, EngineOutcome::Completed)
                                && (background.running() || mapper.has_persistent_tools())
                            {
                                held_bg = background.running();
                                held = Some(outcome);
                                let now = tokio::time::Instant::now();
                                limit_at = Some(now + limit());
                                idle_at = Some(now + idle_limit());
                            } else {
                                reason = "turn ended";
                                break outcome;
                            }
                        }
                        if held.is_some() {
                            held_bg |= background.running();
                            if background.running()
                                || background.follow_up_open()
                                || mapper.has_persistent_tools()
                            {
                                settle_at = None;
                            } else if background.followed() || !held_bg {
                                break held.take().unwrap_or(EngineOutcome::Completed);
                            } else if settle_at.is_none() {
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
    for agent in background.stopped() {
        let stopped = AgUiEvent::Custom {
            name: "background.stopped".into(),
            value: json!({
                "taskId": agent.id, "taskType": "codex_subagent",
                "description": agent.label, "reason": why,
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
    stop_child(&mut process.child).await;
    let _ = events.send(EngineEvent::Finished(outcome)).await;
}

async fn stop_child(child: &mut crate::host::process::ManagedChild) {
    child.terminate();
    let _ = tokio::time::timeout(INTERRUPT_GRACE, child.wait()).await;
}

fn spawn_async_question(
    events: &mpsc::Sender<EngineEvent>,
    steer_tx: &mpsc::UnboundedSender<String>,
    questions: Vec<orbyn_contracts::Question>,
) {
    let (events, steer_tx) = (events.clone(), steer_tx.clone());
    tokio::spawn(async move {
        if let Some(answers) = crate::agents::driver::ask_question(&events, questions.clone()).await
        {
            let text = format_async_question_steer(&questions, &answers);
            if !text.is_empty() {
                let _ = steer_tx.send(text);
            }
        }
    });
}

fn steer_turn(
    rpc: RpcClient,
    session: String,
    turn: String,
    text: String,
    failed: Option<(SteerMessage, mpsc::Sender<EngineEvent>)>,
) {
    let params = json!({
        "threadId": session, "expectedTurnId": turn,
        "input": [{ "type": "text", "text": text, "text_elements": [] }],
    });
    tokio::spawn(async move {
        if let Err(error) = rpc.call("turn/steer", params, CALL_TIMEOUT).await {
            tracing::debug!(%error, "could not steer the run");
            if let Some((steer, events)) = failed {
                let _ = events.send(EngineEvent::SteerFailed(steer)).await;
            }
        }
    });
}

async fn open_error_outcome(
    child: &mut crate::host::process::ManagedChild,
    stderr: &crate::agents::driver::pipes::StderrTail,
    spec: &RunSpec,
    cancel: &CancellationToken,
    error: CoreError,
) -> EngineOutcome {
    if cancel.is_cancelled() {
        return EngineOutcome::Cancelled;
    }
    if matches!(error, CoreError::SessionLost)
        || (spec.resume.is_some() && is_invalid_encrypted_content(&error.to_string()))
    {
        return EngineOutcome::SessionLost;
    }
    if matches!(&error, CoreError::EngineUnavailable(msg) if msg.starts_with(SESSION_BUSY_PREFIX)) {
        return EngineOutcome::Failed(crate::agents::driver::diagnostics::outward(
            &error.to_string(),
        ));
    }
    match tokio::time::timeout(EXIT_WAIT, child.wait())
        .await
        .ok()
        .and_then(Result::ok)
    {
        Some(status) => exit_outcome(Some(status), stderr, spec.resume.is_some()).await,
        None => EngineOutcome::Failed(crate::agents::driver::diagnostics::outward(
            &error.to_string(),
        )),
    }
}

pub(super) fn started_turn(session: &str, params: &Value) -> Option<String> {
    if params
        .get("threadId")
        .and_then(Value::as_str)
        .is_some_and(|t| t != session)
    {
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

/// The `thread/start` or `thread/resume` parameters.
pub(super) fn thread_params(spec: &RunSpec, sandbox: &str) -> Value {
    let mut params = json!({
        "cwd": spec.checkout,
        "approvalPolicy": approval_policy(spec.mode),
        "approvalsReviewer": approvals_reviewer(spec.mode),
        "sandbox": sandbox_mode(spec, sandbox),
        "config": thread_config(spec),
    });
    params["developerInstructions"] = json!(developer_instructions(spec, CONNECTOR_NOTE));
    if let Some(model) = &spec.model {
        params["model"] = json!(model);
    }
    if let Some(tier) = tier_param(spec) {
        params["serviceTier"] = tier;
    }
    params
}

/// The `turn/start` parameters.
pub(super) fn turn_params(
    spec: &RunSpec,
    sandbox: &str,
    session: &str,
    thread: &Value,
) -> Result<Value> {
    let text = match &spec.kind {
        RunKind::Goal(GoalAction::Resume) => "Continue working toward the goal.",
        _ => spec.user_prompt.as_str(),
    };
    let mut params = json!({
        "threadId": session,
        "input": build_turn_input(text, &spec.attachments),
        "cwd": spec.checkout,
        "sandboxPolicy": sandbox_policy(sandbox_mode(spec, sandbox), &spec.checkout, spec.mode),
        "approvalPolicy": approval_policy(spec.mode),
        "approvalsReviewer": approvals_reviewer(spec.mode),
        "model": spec.model,
        "effort": spec.effort,
        "collaborationMode": collaboration_mode(spec, thread)?,
    });
    if let Some(tier) = tier_param(spec) {
        params["serviceTier"] = tier;
    }
    if let Some(cyber) = cyber_access_param(spec) {
        params["cyberAccessProgram"] = cyber;
    }
    if let Some(schema) = &spec.result_schema {
        params["outputSchema"] = schema.clone();
    }
    Ok(params)
}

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

async fn open_turn(
    rpc: &RpcClient,
    spec: &RunSpec,
    sandbox: &str,
    events: &mpsc::Sender<EngineEvent>,
) -> Result<(String, Option<String>)> {
    let init = json!({
        "clientInfo": { "name": "orbyn", "title": "Orbyn Engineering", "version": env!("CARGO_PKG_VERSION") },
        "capabilities": { "experimentalApi": true },
    });
    rpc.call("initialize", init, CALL_TIMEOUT).await?;
    rpc.notify("initialized", None).await?;
    let mut params = thread_params(spec, sandbox);
    let thread = match &spec.resume {
        Some(session) => {
            params["threadId"] = json!(session);
            let res = resume_with_writer_retry(session, &RESUME_WRITER_RETRY_DELAYS, || {
                rpc.call("thread/resume", params.clone(), CALL_TIMEOUT)
            })
            .await;
            match res {
                Ok(thread) => thread,
                Err(e)
                    if is_missing_thread(&e.to_string())
                        || is_invalid_encrypted_content(&e.to_string()) =>
                {
                    return Err(CoreError::SessionLost);
                }
                Err(e) => return Err(e),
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
            let (method, params) = goal_request(action, &session);
            let reply = rpc.call(method, params, CALL_TIMEOUT).await?;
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
    if let Err(error) = rpc
        .call("mcpServerStatus/list", json!({}), TOOLS_LIMIT)
        .await
    {
        tracing::warn!(%error, "the tool status list did not answer before the turn started");
    }
    let params = turn_params(spec, sandbox, &session, &thread)?;
    let turn = rpc.call("turn/start", params, CALL_TIMEOUT).await?;
    Ok((
        session,
        turn.pointer("/turn/id")
            .and_then(Value::as_str)
            .map(str::to_owned),
    ))
}

fn goal_request(action: &GoalAction, session: &str) -> (&'static str, Value) {
    match action {
        GoalAction::Set(obj) => (
            "thread/goal/set",
            json!({ "threadId": session, "objective": obj, "status": "active" }),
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
    }
}

#[cfg(test)]
mod writer_retry_tests {
    use super::*;
    const SESSION: &str = "12345678-1234-1234-1234-123456789abc";
    fn busy() -> CoreError {
        CoreError::EngineUnavailable(format!("thread {SESSION} already has an active writer"))
    }

    #[tokio::test]
    async fn writer_retry_recovers_bounds_and_skips_unrelated_errors() {
        let mut attempts = 0;
        let ok = resume_with_writer_retry(SESSION, &[Duration::ZERO; 2], || {
            attempts += 1;
            std::future::ready(if attempts < 3 {
                Err(busy())
            } else {
                Ok(json!({ "thread": { "id": SESSION } }))
            })
        })
        .await
        .unwrap();
        assert_eq!(
            (attempts, ok.pointer("/thread/id").and_then(Value::as_str)),
            (3, Some(SESSION))
        );

        let mut attempts = 0;
        let err = resume_with_writer_retry(SESSION, &[Duration::ZERO; 3], || {
            attempts += 1;
            std::future::ready(Err(busy()))
        })
        .await
        .unwrap_err()
        .to_string();
        assert_eq!(attempts, 4);
        assert!(err.starts_with(SESSION_BUSY_PREFIX));
        assert!(crate::agents::driver::diagnostics::outward(&err).starts_with(SESSION_BUSY_PREFIX));

        for msg in [
            "thread another-thread already has an active writer",
            "connection closed",
            "thread not found",
            "invalid encrypted content",
        ] {
            let mut n = 0;
            let e = resume_with_writer_retry(SESSION, &[Duration::ZERO], || {
                n += 1;
                std::future::ready(Err(CoreError::EngineUnavailable(msg.into())))
            })
            .await
            .unwrap_err();
            assert_eq!((n, e.to_string().as_str()), (1, msg));
        }

        let cancel = CancellationToken::new();
        let mut n = 0;
        tokio::select! {
            biased;
            () = cancel.cancelled() => {}
            _ = resume_with_writer_retry(SESSION, &RESUME_WRITER_RETRY_DELAYS, || { n += 1; cancel.cancel(); std::future::ready(Err(busy())) }) => panic!("cancelled"),
        }
        assert_eq!(n, 1);
    }
}
