//! One live host process: requests out, frames routed to the run they belong to, and the
//! rules that end it (exit, closed stdout, stalls, malformed frames, an oversized frame,
//! idle). It never restarts anything; it says why it ended and the pool decides.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use super::frames::{
    AskFrame, AuthFrame, HostError, HostSdk, Incoming, RunDone, decode, is_gated, request,
};
use super::process::{Read, Ready, Transport};
use super::state::{CrashInfo, CrashKind, ExitRecord, MalformedWindow, Timings};
use crate::redaction::Redactor;

/// One background task (shell, subagent, or workflow) reported by the engine host.
#[derive(Clone, Debug)]
pub struct BackgroundTaskRecord {
    pub session_id: String,
    pub thread_id: String,
    pub task_id: String,
    pub tool_call_id: Option<String>,
    pub kind: String,
    pub command: Option<String>,
    pub tool: Option<String>,
    pub cwd: Option<String>,
    pub started_at: String,
    pub started_instant: Instant,
    pub stoppable: bool,
}

/// Sink for post-run background task AG-UI events on a deferred session.
pub type BackgroundEventSink = Arc<dyn Fn(&str, AgUiEvent) + Send + Sync>;

fn rfc3339_now() -> String {
    crate::conversation::automations::rfc3339(crate::util::unix_now())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".into())
}

fn optional_str(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn normalize_kind(raw: Option<&str>) -> &'static str {
    match raw {
        Some("shell") => "shell",
        Some("workflow") => "workflow",
        _ => "agent",
    }
}

fn map_ended_state(status: Option<&str>, exit_code: Option<i64>) -> &'static str {
    match status {
        Some("stopped" | "cancelled" | "canceled" | "interrupted") => "stopped",
        Some("killed" | "failed" | "error") => "failed",
        Some("completed" | "exited" | "finished" | "succeeded") => {
            if exit_code.is_some_and(|code| code != 0) {
                "failed"
            } else {
                "finished"
            }
        }
        _ => {
            if exit_code.is_some_and(|code| code != 0) {
                "failed"
            } else {
                "finished"
            }
        }
    }
}

pub(in crate::agents::driver::host) fn background_started_event(
    record: &BackgroundTaskRecord,
) -> AgUiEvent {
    let command = record
        .command
        .as_deref()
        .map(|text| Redactor::locked().labelled(text));
    let tool = record
        .tool
        .as_deref()
        .map(|text| Redactor::locked().labelled(text));
    AgUiEvent::Custom {
        name: "background.task.started".into(),
        value: json!({
            "taskId": record.task_id,
            "toolCallId": record.tool_call_id,
            "kind": record.kind,
            "command": command,
            "tool": tool,
            "cwd": record.cwd,
            "startedAt": record.started_at,
            "stoppable": record.stoppable,
        }),
    }
}

pub(in crate::agents::driver::host) fn background_progress_event(
    task_id: &str,
    record: Option<&BackgroundTaskRecord>,
    event: &Value,
) -> AgUiEvent {
    let tool_call_id = optional_str(event, "toolCallId")
        .or_else(|| record.and_then(|rec| rec.tool_call_id.clone()));
    let output_tail = optional_str(event, "outputTail")
        .or_else(|| optional_str(event, "output"))
        .map(|text| Redactor::locked().labelled(&text));
    let elapsed_secs = event
        .get("elapsedSecs")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| record.map_or(0, |rec| rec.started_instant.elapsed().as_secs()));
    let log_path = optional_str(event, "logPath").or_else(|| optional_str(event, "log_path"));
    AgUiEvent::Custom {
        name: "background.task.progress".into(),
        value: json!({
            "taskId": task_id,
            "toolCallId": tool_call_id,
            "outputTail": output_tail,
            "elapsedSecs": elapsed_secs,
            "logPath": log_path,
        }),
    }
}

pub(in crate::agents::driver::host) fn background_ended_event(
    task_id: &str,
    record: Option<&BackgroundTaskRecord>,
    event: &Value,
) -> AgUiEvent {
    let tool_call_id = optional_str(event, "toolCallId")
        .or_else(|| record.and_then(|rec| rec.tool_call_id.clone()));
    let kind = event
        .get("kind")
        .and_then(Value::as_str)
        .map(|raw| normalize_kind(Some(raw)))
        .unwrap_or_else(|| record.map_or("agent", |rec| rec.kind.as_str()));
    let status = event.get("status").and_then(Value::as_str);
    let exit_code = event
        .get("exit")
        .or_else(|| event.get("exitCode"))
        .and_then(Value::as_i64);
    let state = map_ended_state(status, exit_code);
    let reason = optional_str(event, "reason")
        .or_else(|| (status == Some("killed")).then(|| "killed".to_owned()))
        .map(|text| Redactor::locked().labelled(&text));
    let output_tail = optional_str(event, "outputTail")
        .or_else(|| optional_str(event, "output"))
        .map(|text| Redactor::locked().labelled(&text));
    AgUiEvent::Custom {
        name: "background.task.ended".into(),
        value: json!({
            "taskId": task_id,
            "toolCallId": tool_call_id,
            "kind": kind,
            "state": state,
            "exitCode": exit_code,
            "reason": reason,
            "outputTail": output_tail,
            "endedAt": rfc3339_now(),
        }),
    }
}

pub(in crate::agents::driver::host) fn background_failed_event(
    record: &BackgroundTaskRecord,
    reason: &str,
) -> AgUiEvent {
    AgUiEvent::Custom {
        name: "background.task.ended".into(),
        value: json!({
            "taskId": record.task_id,
            "toolCallId": record.tool_call_id,
            "kind": record.kind,
            "state": "failed",
            "exitCode": Value::Null,
            "reason": reason,
            "outputTail": Value::Null,
            "endedAt": rfc3339_now(),
        }),
    }
}

/// What a run hears from its host.
#[derive(Debug)]
pub enum RunFrame {
    Delta(Value),
    Permission(AskFrame),
    Question(AskFrame),
    Session {
        engine_session_id: Option<String>,
        turn_id: Option<String>,
    },
    /// The host took the prompt: frames after this one are the prompt's own turn.
    Accepted,
    Done(RunDone),
    Background {
        event: Value,
        record: Option<BackgroundTaskRecord>,
    },
}

/// Why a connection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClosedReason {
    /// The host died, stalled or broke the protocol. Open runs failed with it.
    Crash(CrashInfo),
    /// No run and no background work for the idle timeout.
    Idle,
    /// The core closed it: the app is exiting.
    Shutdown,
    /// The person stopped it.
    Stopped,
}

/// Why a request got no answer.
#[derive(Debug)]
pub enum RequestError {
    /// The host never announced this request in `hello.capabilities`; nothing was sent.
    Unsupported(String),
    /// The host answered `ok: false`.
    Failed(HostError),
    /// The host ended before it answered.
    Closed,
}

impl RequestError {
    /// Whether the host answered that this build carries no SDK for the family.
    pub fn sdk_missing(&self) -> bool {
        matches!(self, Self::Failed(error) if error.sdk_missing())
    }
}

/// The connection is closing and takes no new run.
#[derive(Debug)]
pub struct Closing;

struct Route {
    session: String,
    thread: String,
    tx: mpsc::UnboundedSender<RunFrame>,
    background_sink: Option<BackgroundEventSink>,
}

struct DeferredSession {
    thread: String,
    sink: BackgroundEventSink,
}

#[derive(Default)]
struct Book {
    routes: HashMap<u64, Route>,
    /// Background tasks the host reported started and not yet ended, keyed by `task_id`.
    background: HashMap<String, BackgroundTaskRecord>,
    /// Sessions whose `closeSession` was deferred past `runDone` while background tasks remain open.
    deferred: HashMap<String, DeferredSession>,
    closing: bool,
}

struct Pending {
    reply: oneshot::Sender<Result<Value, HostError>>,
    /// The run to tell when this request is accepted; the `send` response does it.
    accepted: Option<u64>,
}

struct Shared {
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, Pending>>,
    book: Mutex<Book>,
    malformed: AtomicU64,
    can_stop_task: bool,
    can_background_hold: bool,
    auth_tx: broadcast::Sender<AuthFrame>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A handle on one live host. Cheap to share.
pub struct Connection {
    pub id: u64,
    pub capabilities: Vec<String>,
    pub host_version: String,
    /// The SDK package and version the host's hello named, when it named both.
    pub sdk: Option<HostSdk>,
    started: Instant,
    /// Unix seconds when this host became ready, for the UI's `since`.
    started_at: i64,
    shared: Arc<Shared>,
    outbox: mpsc::UnboundedSender<String>,
    closed: watch::Receiver<Option<ClosedReason>>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// A run's frames. Dropping it removes the route.
pub struct RunRoute {
    pub frames: mpsc::UnboundedReceiver<RunFrame>,
    send_id: u64,
    shared: Arc<Shared>,
}

impl Drop for RunRoute {
    fn drop(&mut self) {
        lock(&self.shared.book).routes.remove(&self.send_id);
    }
}

impl Connection {
    /// Takes over a transport that finished its handshake and starts watching it.
    pub(crate) fn start(
        transport: Transport,
        ready: Ready,
        id: u64,
        timings: Timings,
        shutdown: CancellationToken,
        stop: CancellationToken,
    ) -> Arc<Self> {
        let can_stop_task = ready.hello.capabilities.iter().any(|cap| cap == "stopTask");
        let can_background_hold = ready.hello.capabilities.iter().any(|cap| cap == "backgroundHold");
        let (auth_tx, _) = broadcast::channel(32);
        let shared = Arc::new(Shared {
            next_id: AtomicU64::new(2), // 1 was `init`.
            pending: Mutex::default(),
            book: Mutex::default(),
            malformed: AtomicU64::new(0),
            can_stop_task,
            can_background_hold,
            auth_tx,
        });
        let (closed_tx, closed) = watch::channel(None);
        let connection = Arc::new(Self {
            id,
            capabilities: ready.hello.capabilities,
            host_version: ready.hello.host,
            sdk: ready.hello.sdk,
            started: Instant::now(),
            started_at: crate::util::unix_now(),
            shared: shared.clone(),
            outbox: transport.outbox.clone(),
            closed,
        });
        tokio::spawn(watch_host(
            transport, shared, timings, shutdown, stop, closed_tx,
        ));
        connection
    }

    pub fn uptime(&self) -> std::time::Duration {
        self.started.elapsed()
    }

    /// Unix seconds when this host became ready.
    pub fn started_at(&self) -> i64 {
        self.started_at
    }

    pub fn has_capability(&self, name: &str) -> bool { self.capabilities.iter().any(|have| have == name) }
    pub fn subscribe_auth(&self) -> broadcast::Receiver<AuthFrame> { self.shared.auth_tx.subscribe() }

    /// An id for a `send`, taken before the request so its route exists before any frame can.
    pub fn next_id(&self) -> u64 {
        self.shared.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Sends `kind` and waits for its response.
    pub async fn request(&self, kind: &str, fields: Value) -> Result<Value, RequestError> {
        self.request_as(self.next_id(), kind, fields).await
    }

    /// `request` under an id taken with `next_id`.
    pub async fn request_as(
        &self,
        id: u64,
        kind: &str,
        fields: Value,
    ) -> Result<Value, RequestError> {
        self.request_inner(id, kind, fields, None).await
    }

    /// A request whose acceptance belongs to run `send_id`: the response dispatches an
    /// `Accepted` frame to that run before this future wakes, so every frame the host
    /// sent before taking the prompt is ordered ahead of it.
    pub async fn request_accepting(
        &self,
        id: u64,
        kind: &str,
        fields: Value,
        send_id: u64,
    ) -> Result<Value, RequestError> {
        self.request_inner(id, kind, fields, Some(send_id)).await
    }

    async fn request_inner(
        &self,
        id: u64,
        kind: &str,
        fields: Value,
        accepted: Option<u64>,
    ) -> Result<Value, RequestError> {
        if is_gated(kind) && !self.has_capability(kind) {
            return Err(RequestError::Unsupported(kind.to_owned()));
        }
        let (tx, rx) = oneshot::channel();
        lock(&self.shared.pending).insert(
            id,
            Pending {
                reply: tx,
                accepted,
            },
        );
        if self.outbox.send(request(id, kind, fields)).is_err() {
            lock(&self.shared.pending).remove(&id);
            return Err(RequestError::Closed);
        }
        match rx.await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(RequestError::Failed(error)),
            Err(_) => Err(RequestError::Closed),
        }
    }

    /// Sends `kind` and does not wait; the answer is ignored.
    pub fn fire(&self, kind: &str, fields: Value) {
        if is_gated(kind) && !self.has_capability(kind) {
            return;
        }
        let _ = self.outbox.send(request(self.next_id(), kind, fields));
    }

    /// Where the frames of `send_id` (and the background frames of `session`) go.
    pub fn register(
        &self,
        send_id: u64,
        session: &str,
        thread: &str,
        background_sink: Option<BackgroundEventSink>,
    ) -> Result<RunRoute, Closing> {
        let mut book = lock(&self.shared.book);
        if book.closing {
            return Err(Closing);
        }
        let (tx, frames) = mpsc::unbounded_channel();
        book.routes.insert(
            send_id,
            Route {
                session: session.to_owned(),
                thread: thread.to_owned(),
                tx,
                background_sink,
            },
        );
        Ok(RunRoute {
            frames,
            send_id,
            shared: self.shared.clone(),
        })
    }

    /// Resolves when the connection has ended, with why.
    pub async fn closed(&self) -> ClosedReason {
        let mut closed = self.closed.clone();
        loop {
            if let Some(reason) = closed.borrow_and_update().clone() {
                return reason;
            }
            if closed.changed().await.is_err() {
                return ClosedReason::Crash(CrashInfo::new(
                    CrashKind::Exited,
                    "The engine host connection was dropped.",
                ));
            }
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.borrow().is_some()
    }

    /// Background tasks reported started and not yet ended.
    pub fn open_background(&self) -> usize {
        lock(&self.shared.book).background.len()
    }

    /// Whether `session_id` has an active deferred-close observer holding it open past `runDone`.
    pub fn is_session_deferred(&self, session_id: &str) -> bool {
        lock(&self.shared.book).deferred.contains_key(session_id)
    }

    /// Removes and returns all open background tasks for `session_id`, also clearing any
    /// deferred-close observer for that session.
    pub fn take_open_background_for_session(&self, session_id: &str) -> Vec<BackgroundTaskRecord> {
        let mut book = lock(&self.shared.book);
        book.deferred.remove(session_id);
        let ids: Vec<String> = book
            .background
            .iter()
            .filter(|(_, record)| record.session_id == session_id)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| book.background.remove(&id))
            .collect()
    }

    /// Sends `stopTask` for an open background task. Returns `Ok(false)` if no such task is
    /// running or the host cannot stop tasks.
    pub async fn stop_background_task(&self, task_id: &str) -> Result<bool, RequestError> {
        let session_id = {
            let book = lock(&self.shared.book);
            book.background
                .get(task_id)
                .filter(|record| record.stoppable)
                .map(|record| record.session_id.clone())
        };
        let Some(session_id) = session_id else {
            return Ok(false);
        };
        let reply = self
            .request(
                "stopTask",
                json!({ "sessionId": session_id, "taskId": task_id }),
            )
            .await?;
        Ok(reply
            .get("stopped")
            .and_then(Value::as_bool)
            .unwrap_or(true))
    }

    /// Sends `stopTask` for an open background task belonging to `thread_id`.
    pub async fn stop_background_task_for_thread(
        &self,
        thread_id: &str,
        task_id: &str,
    ) -> Result<bool, RequestError> {
        let matches = {
            let book = lock(&self.shared.book);
            book.background
                .get(task_id)
                .is_some_and(|record| record.thread_id == thread_id && record.stoppable)
        };
        if !matches {
            return Ok(false);
        }
        self.stop_background_task(task_id).await
    }

    /// The threads that have a run open, each once, in order.
    pub fn open_threads(&self) -> Vec<String> {
        let mut threads: Vec<String> = lock(&self.shared.book)
            .routes
            .values()
            .map(|route| route.thread.clone())
            .collect();
        threads.sort();
        threads.dedup();
        threads
    }

    /// Runs with an open route.
    pub fn open_runs(&self) -> usize {
        lock(&self.shared.book).routes.len()
    }

    /// Frames dropped as malformed so far.
    pub fn malformed_count(&self) -> u64 {
        self.shared.malformed.load(Ordering::Relaxed)
    }
}

fn dispatch(
    shared: &Shared,
    frame: Incoming,
    pings: &mut HashSet<u64>,
    outbox: &mpsc::UnboundedSender<String>,
) -> bool {
    let route = |send_id: u64, frame: RunFrame| {
        let book = lock(&shared.book);
        if let Some(route) = book.routes.get(&send_id) {
            let _ = route.tx.send(frame);
        }
    };
    match frame {
        Incoming::Hello(_) => {}
        Incoming::Response(response) => {
            if pings.remove(&response.id) {
                pings.clear();
                return true;
            }
            if let Some(pending) = lock(&shared.pending).remove(&response.id) {
                if let Some(send_id) = pending.accepted
                    && response.result.is_ok()
                {
                    route(send_id, RunFrame::Accepted);
                }
                let _ = pending.reply.send(response.result);
            }
        }
        Incoming::Delta { send_id, update } => route(send_id, RunFrame::Delta(update)),
        Incoming::Permission(ask) => route(ask.send_id, RunFrame::Permission(ask)),
        Incoming::Question(ask) => route(ask.send_id, RunFrame::Question(ask)),
        Incoming::Session {
            send_id,
            engine_session_id,
            turn_id,
        } => route(
            send_id,
            RunFrame::Session {
                engine_session_id,
                turn_id,
            },
        ),
        Incoming::RunDone(done) => {
            // Exactly one `runDone` reaches a run: the route goes with it, so a second is dropped.
            // Atomically hand off open background tasks to `book.deferred` under the same lock so
            // no `background` frame between `runDone` and `Run::drive` cleanup can be dropped.
            let removed = {
                let mut book = lock(&shared.book);
                let removed = book.routes.remove(&done.send_id);
                if let Some(route) = removed.as_ref()
                    && shared.can_background_hold
                    && !book.closing
                    && book
                        .background
                        .values()
                        .any(|record| record.session_id == route.session)
                {
                    let sink = route
                        .background_sink
                        .clone()
                        .unwrap_or_else(|| Arc::new(|_, _| {}));
                    book.deferred.insert(
                        route.session.clone(),
                        DeferredSession {
                            thread: route.thread.clone(),
                            sink,
                        },
                    );
                }
                removed
            };
            if let Some(route) = removed {
                let _ = route.tx.send(RunFrame::Done(done));
            }
        }
        Incoming::Log { level, event } => record_log(&level, event.as_ref()),
        Incoming::Auth(auth) => { let _ = shared.auth_tx.send(auth); }
        Incoming::Background { session_id, event } => {
            let mut deferred_emit: Option<(BackgroundEventSink, String, AgUiEvent, bool)> = None;
            {
                let mut book = lock(&shared.book);
                let thread_id = book
                    .routes
                    .values()
                    .find(|route| route.session == session_id)
                    .map(|route| route.thread.clone())
                    .or_else(|| {
                        book.deferred
                            .get(&session_id)
                            .map(|deferred| deferred.thread.clone())
                    })
                    .unwrap_or_default();
                let id = event.get("id").and_then(Value::as_str).map(str::to_owned);
                let event_type = event.get("type").and_then(Value::as_str);
                let record = match (event_type, id.as_deref()) {
                    (Some("started"), Some(id)) => {
                        let rec = BackgroundTaskRecord {
                            session_id: session_id.clone(),
                            thread_id: thread_id.clone(),
                            task_id: id.to_owned(),
                            tool_call_id: optional_str(&event, "toolCallId"),
                            kind: normalize_kind(event.get("kind").and_then(Value::as_str))
                                .to_owned(),
                            command: optional_str(&event, "command"),
                            tool: optional_str(&event, "tool")
                                .or_else(|| optional_str(&event, "description")),
                            cwd: optional_str(&event, "cwd"),
                            started_at: rfc3339_now(),
                            started_instant: Instant::now(),
                            stoppable: shared.can_stop_task,
                        };
                        book.background.insert(id.to_owned(), rec.clone());
                        Some(rec)
                    }
                    (Some("progress"), Some(id)) => book.background.get(id).cloned(),
                    (Some("ended"), Some(id)) => book.background.remove(id),
                    _ => None,
                };
                if let Some(route) = book
                    .routes
                    .values()
                    .find(|route| route.session == session_id)
                {
                    let _ = route.tx.send(RunFrame::Background { event, record });
                } else if let Some(deferred) = book.deferred.get(&session_id) {
                    let agui = match (event_type, id.as_deref()) {
                        (Some("started"), _) => record.as_ref().map(background_started_event),
                        (Some("progress"), Some(id)) => {
                            Some(background_progress_event(id, record.as_ref(), &event))
                        }
                        (Some("ended"), Some(id)) => {
                            Some(background_ended_event(id, record.as_ref(), &event))
                        }
                        _ => None,
                    };
                    let still_open = book
                        .background
                        .values()
                        .any(|rec| rec.session_id == session_id);
                    let sink = deferred.sink.clone();
                    let thread = deferred.thread.clone();
                    let should_close = !still_open;
                    if should_close {
                        book.deferred.remove(&session_id);
                    }
                    if let Some(agui) = agui {
                        deferred_emit = Some((sink, thread, agui, should_close));
                    } else if should_close {
                        let req_id = shared.next_id.fetch_add(1, Ordering::Relaxed);
                        let _ = outbox.send(request(
                            req_id,
                            "closeSession",
                            json!({ "sessionId": session_id }),
                        ));
                    }
                }
            }
            if let Some((sink, thread, agui, should_close)) = deferred_emit {
                sink(&thread, agui);
                if should_close {
                    let req_id = shared.next_id.fetch_add(1, Ordering::Relaxed);
                    let _ = outbox.send(request(
                        req_id,
                        "closeSession",
                        json!({ "sessionId": session_id }),
                    ));
                }
            }
        }
    }
    false
}

/// One `log` frame from the host. A frame that carries an `envAdded` event names the keys the Claude family
/// added to a confined child's environment: keys only, never a value, and worth an info line because they are
/// the one part of that child environment the host chose. Every other frame stays at debug, as before.
fn record_log(level: &str, event: Option<&Value>) {
    let added = event
        .filter(|event| event.get("type").and_then(Value::as_str) == Some("envAdded"))
        .and_then(|event| event.get("keys"))
        .and_then(Value::as_array)
        .map(|keys| keys.iter().filter_map(Value::as_str).collect::<Vec<_>>());
    if let Some(keys) = added {
        tracing::info!(keys = ?keys, "engine host added environment keys");
    } else {
        tracing::debug!(level, "engine host log");
    }
}

async fn sleep_until_opt(due: Option<tokio::time::Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

async fn crash(
    transport: &mut Transport,
    kind: CrashKind,
    what: &str,
    exit: Option<ExitRecord>,
) -> CrashInfo {
    let mut exit = exit;
    if exit.is_none() {
        // Closed output usually means the process is gone; give its exit status a moment to arrive.
        let waited =
            tokio::time::timeout(std::time::Duration::from_secs(1), transport.child.wait()).await;
        exit = waited
            .ok()
            .map(|status| status.map(ExitRecord::of).unwrap_or_default());
    }
    transport.stderr.drained().await;
    let mut info = CrashInfo::new(kind, what).with_stderr(&transport.stderr.text());
    info.exit = exit;
    if let Some(exit) = exit {
        info.message = format!("{what} ({})", exit.describe());
    }
    info
}

async fn watch_host(
    mut transport: Transport,
    shared: Arc<Shared>,
    timings: Timings,
    shutdown: CancellationToken,
    stop: CancellationToken,
    closed: watch::Sender<Option<ClosedReason>>,
) {
    let mut malformed = MalformedWindow::default();
    let mut pings: HashSet<u64> = HashSet::new();
    let mut misses = 0u32;
    let mut idle_since: Option<Instant> = None;
    let mut exit: Option<ExitRecord> = None;
    let mut ticker = tokio::time::interval_at(
        tokio::time::Instant::now() + timings.ping_every,
        timings.ping_every,
    );
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // After the process exits its last frames may still be in the pipe; they are read first.
    let mut drain_until: Option<tokio::time::Instant> = None;
    let reason = loop {
        tokio::select! {
            biased;
            () = shutdown.cancelled() => {
                lock(&shared.book).closing = true;
                break ClosedReason::Shutdown;
            }
            () = stop.cancelled() => {
                lock(&shared.book).closing = true;
                break ClosedReason::Stopped;
            }
            item = transport.lines.recv() => match item {
                None | Some(Read::Eof) => {
                    break ClosedReason::Crash(crash(&mut transport, CrashKind::ClosedOutput, "The engine host closed its output", exit).await);
                }
                Some(Read::TooLong) => {
                    break ClosedReason::Crash(crash(&mut transport, CrashKind::Oversize, "The engine host sent a frame over 8 MiB.", exit).await);
                }
                Some(Read::Failed(error)) => {
                    break ClosedReason::Crash(crash(&mut transport, CrashKind::ClosedOutput, &format!("The engine host pipe failed: {error}"), exit).await);
                }
                Some(Read::Malformed) => {
                    shared.malformed.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!("dropped an engine host line that is not UTF-8");
                    if malformed.record(Instant::now(), &timings) {
                        break ClosedReason::Crash(crash(&mut transport, CrashKind::Malformed, "The engine host sent too many malformed frames.", exit).await);
                    }
                }
                Some(Read::Line(line)) => match decode(&line) {
                    Ok(frame) => {
                        if dispatch(&shared, frame, &mut pings, &transport.outbox) {
                            misses = 0;
                        }
                    }
                    Err(error) => {
                        shared.malformed.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(%error, "dropped a malformed engine host frame");
                        if malformed.record(Instant::now(), &timings) {
                            break ClosedReason::Crash(crash(&mut transport, CrashKind::Malformed, "The engine host sent too many malformed frames.", exit).await);
                        }
                    }
                },
            },
            status = transport.child.wait(), if exit.is_none() => {
                exit = Some(status.map(ExitRecord::of).unwrap_or_default());
                drain_until = Some(tokio::time::Instant::now() + std::time::Duration::from_millis(500));
            }
            () = sleep_until_opt(drain_until), if drain_until.is_some() => {
                break ClosedReason::Crash(crash(&mut transport, CrashKind::Exited, "The engine host exited", exit).await);
            }
            _ = ticker.tick() => {
                let (runs, background) = {
                    let book = lock(&shared.book);
                    (book.routes.len(), book.background.len())
                };
                if runs > 0 {
                    idle_since = None;
                    if !pings.is_empty() {
                        misses += 1;
                        if misses >= timings.ping_misses {
                            break ClosedReason::Crash(crash(&mut transport, CrashKind::Stalled, "The engine host stopped answering.", exit).await);
                        }
                    }
                    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
                    pings.insert(id);
                    let _ = transport.outbox.send(request(id, "ping", Value::Null));
                } else {
                    pings.clear();
                    misses = 0;
                    if background > 0 {
                        idle_since = None;
                    } else if let Some(limit) = timings.idle_stop {
                        let since = *idle_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= limit {
                            // Decided under the lock, so no run can slip in as it stops.
                            let mut book = lock(&shared.book);
                            if book.routes.is_empty() && book.background.is_empty() {
                                book.closing = true;
                                break ClosedReason::Idle;
                            }
                        }
                    }
                }
            }
        }
    };
    if let ClosedReason::Crash(text) = &reason {
        tracing::warn!(kind = ?text.kind, exit = ?exit.map(|exit| exit.describe()), "{}", text.message);
    }
    let deferred_failed: Vec<(BackgroundEventSink, String, AgUiEvent)> = {
        let mut book = lock(&shared.book);
        book.closing = true;
        let fail_reason = if matches!(reason, ClosedReason::Crash(_)) {
            "terminated_without_result"
        } else {
            "terminated_on_run_end"
        };
        let deferred = std::mem::take(&mut book.deferred);
        let mut events = Vec::new();
        for (session_id, observer) in deferred {
            let open_ids: Vec<String> = book
                .background
                .iter()
                .filter(|(_, rec)| rec.session_id == session_id)
                .map(|(task_id, _)| task_id.clone())
                .collect();
            for task_id in open_ids {
                if let Some(rec) = book.background.remove(&task_id) {
                    events.push((
                        observer.sink.clone(),
                        observer.thread.clone(),
                        background_failed_event(&rec, fail_reason),
                    ));
                }
            }
        }
        events
    };
    for (sink, thread, event) in deferred_failed {
        sink(&thread, event);
    }
    // Runs read the reason first, then find their routes gone.
    let _ = closed.send(Some(reason.clone()));
    lock(&shared.pending).clear();
    lock(&shared.book).routes.clear();
    transport.close_stdin.cancel();
    if matches!(reason, ClosedReason::Crash(_)) && exit.is_none() {
        transport.child.terminate();
    }
    if tokio::time::timeout(timings.exit_grace, transport.child.wait())
        .await
        .is_err()
    {
        transport.child.terminate();
        let _ = tokio::time::timeout(timings.exit_grace, transport.child.wait()).await;
    }
    // Dropping the transport kills whatever is left of the tree.
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata};

    use super::*;

    thread_local! {
        /// The lines `Capture` recorded on this thread. Thread-local, so the module's two tests never share them.
        static LINES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    #[derive(Default)]
    struct Fields(String);

    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            use std::fmt::Write as _;
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }

    /// Keeps the text of every event recorded on this thread, so a test reads what the connection logged.
    struct Capture;

    impl tracing::Subscriber for Capture {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, _: &Record<'_>) {}

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut fields = Fields::default();
            event.record(&mut fields);
            let meta = event.metadata();
            let line = format!("{} {}{}", meta.level(), meta.target(), fields.0);
            LINES.with(|lines| lines.borrow_mut().push(line));
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    fn capture(frame: &str) -> String {
        LINES.with(|lines| lines.borrow_mut().clear());
        let shared = Shared {
            next_id: AtomicU64::new(2),
            pending: Mutex::default(),
            book: Mutex::default(),
            malformed: AtomicU64::new(0),
            can_stop_task: false, can_background_hold: false,
            auth_tx: broadcast::channel(8).0,
        };
        let (outbox, _rx) = mpsc::unbounded_channel();
        let frame = decode(frame).unwrap();
        assert!(matches!(frame, Incoming::Log { .. }), "a log frame");
        tracing::subscriber::with_default(Capture, || {
            dispatch(&shared, frame, &mut HashSet::new(), &outbox);
        });
        LINES.with(|lines| lines.borrow().join("\n"))
    }

    #[test]
    fn a_host_log_frame_records_the_environment_keys_it_added() {
        let logged = capture(
            r#"{"type":"log","level":"info","event":{"type":"envAdded","keys":["CLAUDE_CODE_ADDED","CLAUDE_AGENT_SDK_ADDED"]}}"#,
        );
        assert!(logged.contains("INFO"), "{logged}");
        assert!(
            logged.contains("engine host added environment keys"),
            "{logged}"
        );
        assert!(logged.contains("CLAUDE_CODE_ADDED"), "{logged}");
        assert!(logged.contains("CLAUDE_AGENT_SDK_ADDED"), "{logged}");
    }

    #[test]
    fn a_host_log_frame_without_added_keys_stays_a_debug_line() {
        let logged =
            capture(r#"{"type":"log","level":"warn","event":{"type":"holdingResult","sendId":3}}"#);
        assert!(logged.contains("DEBUG"), "{logged}");
        assert!(!logged.contains("added environment keys"), "{logged}");
    }
}
