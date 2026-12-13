//! Log-following streams. A client always reads from the log: replay and live
//! are the same loop, so the switch between them cannot gap or duplicate.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{MatchedPath, Path, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt, stream};
use orbyn_contracts::{AgUiEvent, ApprovalState, ThreadEvent};
use orbyn_core::{Core, CoreError};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;

use crate::http::{ApiJson, ApiResult, AppState, QueryMap};
use axum::Router;
use axum::routing::{get, post};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/shell/events", get(shell_events))
        .route("/api/shell/aux-events", get(shell_aux_events))
        .route("/api/updates/events", get(update_events))
        .route("/api/environment/events", get(environment_events))
        .route("/api/threads/{id}/events", get(thread_events))
        .route("/api/engines/update-events", get(engine_update_events))
        .route("/agui/threads/{id}", post(agui_run))
}

const BATCH: u32 = 500;
const KEEP_ALIVE: Duration = Duration::from_secs(15);
const ENVIRONMENT_POLL: Duration = Duration::from_millis(750);
/// The actor recorded for decisions arriving through the AG-UI endpoint.
const AGUI_ACTOR: &str = "agui-client";

pub(super) struct Follower {
    core: Arc<Core>,
    thread_id: String,
    cursor: i64,
    wake: watch::Receiver<i64>,
}

impl Follower {
    /// The wake receiver exists before the first read, so a commit between a
    /// read and the wait still ends the wait.
    pub(super) async fn next_batch(&mut self) -> Option<Vec<ThreadEvent>> {
        loop {
            let batch = match self
                .core
                .store
                .events_after(&self.thread_id, self.cursor, BATCH)
            {
                Ok(batch) => batch,
                Err(error) => {
                    tracing::warn!(%error, "could not read the event log");
                    return None;
                }
            };
            if let Some(last) = batch.last() {
                self.cursor = last.seq;
                return Some(batch);
            }
            // A closed channel means the thread was deleted.
            self.wake.changed().await.ok()?;
        }
    }
}

pub(super) fn follower(core: &Arc<Core>, thread_id: &str, cursor: i64) -> Follower {
    let wake = core.store.hub().subscribe(thread_id);
    Follower {
        core: core.clone(),
        thread_id: thread_id.to_owned(),
        cursor,
        wake,
    }
}

fn log_frame(event: &ThreadEvent) -> Option<Result<Event, Infallible>> {
    match Event::default().id(event.seq.to_string()).json_data(event) {
        Ok(frame) => Some(Ok(frame)),
        Err(error) => {
            tracing::warn!(%error, "could not encode an event");
            None
        }
    }
}

pub async fn thread_events(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    query: QueryMap,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    state.core.store.thread(&id)?;
    let cursor = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .or_else(|| query.get("after").map(String::as_str))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let newest = state.core.store.latest_seq(&id)?;
    let stale_cursor = cursor > newest;
    let resync = if stale_cursor {
        Some(Ok(Event::default()
            .event("resync")
            .json_data(json!({ "reason": "cursor_ahead", "newest": newest }))
            .expect("a resync event serializes")))
    } else {
        None
    };
    let start_cursor = if stale_cursor { 0 } else { cursor };
    let frames = stream::iter(resync).chain(
        stream::unfold(
            follower(&state.core, &id, start_cursor),
            |mut log| async move {
                let batch = log.next_batch().await?;
                Some((batch, log))
            },
        )
        .flat_map(|batch| stream::iter(batch.iter().filter_map(log_frame).collect::<Vec<_>>())),
    );
    Ok(Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)))
}

/// `GET /api/updates/events`: the current status, then each change. A slow client
/// skips intermediate states, because only the newest one matters to a badge.
pub async fn update_events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let changes = state.core.updates.watch();
    let updates = state.core.updates.clone();
    let frames = stream::unfold(
        (updates, changes, true),
        |(updates, mut changes, first)| async move {
            if !first && !changes.changed().await {
                return None;
            }
            // Read now, and keep the answer, so the next poll is instant and current.
            let status = updates.cached_status(true).await;
            let frame = Event::default().json_data(&status).ok()?;
            Some((Ok(frame), (updates, changes, false)))
        },
    );
    Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}

/// The published theme, then each change: what both `GET /api/environment/events` and the multiplexed stream send. A cleared theme
/// sends nothing: a viewer keeps the theme it has.
pub(super) fn environment_stream(
    core: Arc<Core>,
) -> impl Stream<Item = orbyn_contracts::EnvironmentTheme> {
    stream::unfold(None, move |last| {
        let core = core.clone();
        async move {
            loop {
                let current = match core.environment_theme() {
                    Ok(current) => current,
                    Err(error) => {
                        tracing::warn!(%error, "could not read the environment theme");
                        None
                    }
                };
                if let Some(theme) = current
                    && last.as_ref() != Some(&theme)
                {
                    return Some((theme.clone(), Some(theme)));
                }
                tokio::time::sleep(ENVIRONMENT_POLL).await;
            }
        }
    })
}

/// `GET /api/environment/events`: the published theme, then each change. A viewer
/// applies a frame only when its `set_at` is newer than the one it last applied.
pub async fn environment_events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let frames = environment_stream(state.core.clone())
        .filter_map(|theme| async move { Event::default().json_data(&theme).ok().map(Ok) });
    Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}

/// Each step of an engine update from now on. A client that falls behind ends the stream, since it may have missed a `finished`.
pub(super) fn engine_update_stream(
    core: &Core,
) -> impl Stream<Item = orbyn_contracts::EngineUpdateProgress> + use<> {
    stream::unfold(core.engines.update_events(), |mut events| async move {
        // Lagging ends the stream too.
        let event = events.recv().await.ok()?;
        Some((event, events))
    })
}

/// `GET /api/engines/update-events`: each step of an engine update from now on. A
/// client that falls behind is disconnected, since it may have missed a `finished`;
/// it reconnects and forgets what it showed.
pub async fn engine_update_events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let frames = engine_update_stream(&state.core)
        .filter_map(|event| async move { Event::default().json_data(&event).ok().map(Ok) });
    Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}

/// What the shell sends the windows: the events held while no window was there, then each one. The counted watch lives as long as
/// this stream.
pub(super) fn shell_stream(
    core: &Core,
    auxiliary: bool,
) -> impl Stream<Item = orbyn_contracts::ShellEvent> + use<> {
    let mut watch = if auxiliary {
        core.shell.watch_auxiliary()
    } else {
        core.shell.watch()
    };
    let held = std::mem::take(&mut watch.held).into_iter();
    stream::unfold((watch, held), |(mut watch, mut held)| async move {
        let event = match held.next() {
            Some(event) => event,
            None => loop {
                match watch.events.recv().await {
                    Ok(event) => break event,
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return None,
                }
            },
        };
        Some((event, (watch, held)))
    })
}

/// What the shell sends the windows. The counted watch lives as long as this stream.
pub async fn shell_events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let frames = shell_stream(&state.core, false)
        .filter_map(|event| async move { Event::default().json_data(&event).ok().map(Ok) });
    Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}

pub async fn shell_aux_events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let frames = shell_stream(&state.core, true)
        .filter_map(|event| async move { Event::default().json_data(&event).ok().map(Ok) });
    Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}

/// Projects the thread log onto one external AG-UI run. A paused CLI stays alive
/// here, so a pending approval ends the external run with an interrupt while the
/// engine holds, and `resume[]` picks the same engine run back up.
struct Projection {
    log: Follower,
    run_id: String,
    outgoing: VecDeque<Value>,
    /// Text messages that are not the agent's own words, so their content and end
    /// stay out too: the run's prompt echo, a steer and anything an engine echoes.
    own_words: std::collections::HashSet<String>,
    finished: bool,
}

impl Projection {
    fn project(&mut self, event: &ThreadEvent) {
        match &event.event {
            AgUiEvent::RunStarted { .. } => {}
            AgUiEvent::TextMessageStart { message_id, role } => {
                if role.as_str() == "assistant" {
                    self.forward(&event.event);
                } else {
                    self.own_words.insert(message_id.clone());
                }
            }
            AgUiEvent::TextMessageContent { message_id, .. }
            | AgUiEvent::TextMessageEnd { message_id }
                if message_id.ends_with(":prompt") || self.own_words.contains(message_id) => {}
            AgUiEvent::RunFinished { outcome, .. } => {
                self.finish(json!({
                    "type": "RUN_FINISHED",
                    "threadId": self.log.thread_id,
                    "runId": self.run_id,
                    "outcome": outcome,
                }));
            }
            AgUiEvent::RunError { .. } => {
                if let Ok(frame) = serde_json::to_value(&event.event) {
                    self.finish(frame);
                }
            }
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "approval"
                && content.get("state") == Some(&json!(ApprovalState::Pending)) =>
            {
                let interrupts = self.open_interrupts();
                if interrupts.is_empty() {
                    self.forward(&event.event);
                } else {
                    self.finish(json!({
                        "type": "RUN_FINISHED",
                        "threadId": self.log.thread_id,
                        "runId": self.run_id,
                        "outcome": { "type": "interrupt", "interrupts": interrupts },
                    }));
                }
            }
            // They carry the person's typed prompt text, which an external run never sees.
            // They carry the person's typed prompt text, which an external run never sees.
            AgUiEvent::Custom { name, .. } if name == "steer.failed" || name == "steer.state" => {}
            other => self.forward(other),
        }
    }

    fn forward(&mut self, event: &AgUiEvent) {
        if let Ok(frame) = serde_json::to_value(event) {
            self.outgoing.push_back(frame);
        }
    }

    fn finish(&mut self, frame: Value) {
        self.outgoing.push_back(frame);
        self.finished = true;
    }

    fn open_interrupts(&self) -> Vec<Value> {
        let pending = self
            .log
            .core
            .store
            .pending_for_thread(&self.log.thread_id)
            .unwrap_or_default();
        pending
            .into_iter()
            .map(|approval| {
                json!({
                    "id": approval.id,
                    "reason": "tool_approval",
                    "message": approval.summary,
                    "metadata": { "kind": approval.kind, "detail": approval.detail },
                })
            })
            .collect()
    }

    async fn next_frame(&mut self) -> Option<Value> {
        loop {
            if let Some(frame) = self.outgoing.pop_front() {
                return Some(frame);
            }
            if self.finished {
                return None;
            }
            for event in self.log.next_batch().await? {
                if self.finished {
                    break;
                }
                self.project(&event);
            }
        }
    }
}

fn run_error(message: &str, code: &str) -> Value {
    json!({ "type": "RUN_ERROR", "message": message, "code": code })
}

fn sse_of(frames: impl Stream<Item = Value> + Send + 'static) -> Response {
    let frames = frames.map(|frame| Ok::<_, Infallible>(Event::default().data(frame.to_string())));
    Sse::new(frames)
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
        .into_response()
}

fn prompt_of(input: &Value) -> Option<String> {
    let message = input
        .get("messages")?
        .as_array()?
        .iter()
        .rev()
        .find(|message| message.get("role").and_then(Value::as_str) == Some("user"))?;
    match message.get("content")? {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => {
            let text: Vec<&str> = parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect();
            (!text.is_empty()).then(|| text.join("\n"))
        }
        _ => None,
    }
}

/// Applies `resume[]` and returns the log position to continue from.
fn apply_resume(core: &Core, thread_id: &str, resume: &[Value]) -> Result<i64, String> {
    let open = core
        .store
        .pending_for_thread(thread_id)
        .map_err(|error| error.public_message())?;
    let answers = |id: &str| {
        resume
            .iter()
            .any(|entry| entry.get("interruptId").and_then(Value::as_str) == Some(id))
    };
    if !open.iter().all(|approval| answers(&approval.id)) {
        return Err("A resume must answer every open interrupt.".into());
    }
    let mut cursor = 0;
    for entry in resume {
        let id = entry
            .get("interruptId")
            .and_then(Value::as_str)
            .ok_or_else(|| "A resume entry has no interruptId.".to_owned())?;
        let approval = core
            .store
            .approval(id)
            .map_err(|error| error.public_message())?;
        if approval.thread_id != thread_id {
            return Err("That interrupt belongs to another thread.".into());
        }
        let resolved = entry.get("status").and_then(Value::as_str) == Some("resolved");
        let allow = resolved && entry.pointer("/payload/approved") == Some(&Value::Bool(true));
        match core.gate.decide(id, allow, false, AGUI_ACTOR) {
            // A repeated resume is safe to replay.
            Ok(_) | Err(CoreError::AlreadyDecided(_)) => {}
            Err(error) => return Err(error.public_message()),
        }
        let (_, seq) = core
            .store
            .approval_position(id)
            .map_err(|error| error.public_message())?;
        cursor = cursor.max(seq);
    }
    Ok(cursor)
}

/// `POST /agui/threads/:id`. A plain run is `Local`. A non-empty `resume[]` answers an interrupt, which approves or denies a
/// pending request exactly as `POST /api/approvals/{id}/decide` does, so it needs the person key too (#441): without it a
/// process holding only the service token could approve its own request here.
pub async fn agui_run(
    State(state): State<AppState>,
    matched: MatchedPath,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<Value>,
) -> ApiResult<Response> {
    let core = state.core.clone();
    if input
        .get("resume")
        .and_then(Value::as_array)
        .is_some_and(|resume| !resume.is_empty())
    {
        state
            .access
            .person_check_field(&headers, "POST", matched.as_str(), "resume")?;
    }
    core.store.thread(&id)?;
    if input.get("threadId").and_then(Value::as_str) != Some(id.as_str()) {
        return Err(CoreError::Invalid("threadId does not match this thread.".into()).into());
    }
    let run_id = input
        .get("runId")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::Invalid("runId is required.".into()))?
        .to_owned();
    let started = json!({ "type": "RUN_STARTED", "threadId": id, "runId": run_id });
    // Subscribed first, so nothing committed during admission is missed.
    let wake = core.store.hub().subscribe(&id);

    let cursor = match input.get("resume").and_then(Value::as_array) {
        Some(resume) if !resume.is_empty() => apply_resume(&core, &id, resume),
        _ => admit(&core, &id, &input),
    };
    let cursor = match cursor {
        Ok(cursor) => cursor,
        Err(message) => {
            let frames = vec![started, run_error(&message, "rejected")];
            return Ok(sse_of(stream::iter(frames)));
        }
    };
    let projection = Projection {
        log: Follower {
            core: core.clone(),
            thread_id: id,
            cursor,
            wake,
        },
        run_id,
        outgoing: VecDeque::from([started]),
        own_words: std::collections::HashSet::new(),
        finished: false,
    };
    let frames = stream::unfold(projection, |mut projection| async move {
        let frame = projection.next_frame().await?;
        Some((frame, projection))
    });
    Ok(sse_of(frames))
}

fn admit(core: &Arc<Core>, thread_id: &str, input: &Value) -> Result<i64, String> {
    let open = core
        .store
        .pending_for_thread(thread_id)
        .map_err(|error| error.public_message())?;
    if !open.is_empty() {
        return Err("This thread has open interrupts. Resume them first.".into());
    }
    let prompt =
        prompt_of(input).ok_or_else(|| "The input has no user message to run.".to_owned())?;
    let cursor = core
        .store
        .latest_seq(thread_id)
        .map_err(|error| error.public_message())?;
    core.runs
        .admit(thread_id, &prompt, AGUI_ACTOR)
        .map_err(|error| error.public_message())?;
    Ok(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shell_stream_roles_keep_other_events() {
        let folder = super::super::fixture::TempDir::new("orbynd-shell-roles");
        let core = Arc::new(
            Core::open(orbyn_core::CoreConfig::new(
                folder.path().join("data"),
                "http://127.0.0.1:1".into(),
            ))
            .unwrap(),
        );
        let state = AppState {
            core: core.clone(),
            access: Arc::new(crate::Access::new("token", vec![], None)),
            remote: false,
            ui_dir: None,
            images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
        };
        let mut auxiliary = Box::pin(
            shell_aux_events(State(state.clone()))
                .await
                .into_response()
                .into_body()
                .into_data_stream(),
        );
        let intent = orbyn_contracts::ShellEvent::ShowPreview {
            thread_id: "t".into(),
            tab_id: "p".into(),
        };
        core.shell.publish_for_test(intent.clone());
        let received = auxiliary.next().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&received).contains("\"type\":\"show_preview\""));
        let mut main = Box::pin(
            shell_events(State(state))
                .await
                .into_response()
                .into_body()
                .into_data_stream(),
        );
        let received = main.next().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&received).contains("\"type\":\"show_preview\""));
        assert!(
            tokio::time::timeout(Duration::from_millis(25), main.next())
                .await
                .is_err()
        );
        assert!(
            core.shell
                .on_line(r#"{"type":"menu_command","command":"usage.open"}"#)
        );
        for stream in [&mut auxiliary, &mut main] {
            let received = stream.next().await.unwrap().unwrap();
            assert!(String::from_utf8_lossy(&received).contains("\"command\":\"usage.open\""));
        }
    }

    #[test]
    fn prompt_is_the_last_user_message_in_either_shape() {
        let input = json!({ "messages": [
            { "role": "user", "content": "first" },
            { "role": "assistant", "content": "x" },
            { "role": "user", "content": [{ "type": "text", "text": "second" }] },
        ]});
        assert_eq!(prompt_of(&input).as_deref(), Some("second"));
        assert_eq!(prompt_of(&json!({ "messages": [] })), None);
    }

    #[tokio::test]
    async fn steer_markers_stay_out_of_an_external_run() {
        let folder = super::super::fixture::TempDir::new("orbynd-stream");
        let dir = folder.path().to_owned();
        let core = Arc::new(
            Core::open(orbyn_core::CoreConfig::new(
                dir.join("data"),
                "http://127.0.0.1:1".into(),
            ))
            .unwrap(),
        );
        let mut projection = Projection {
            log: follower(&core, "t", 0),
            run_id: "r".into(),
            outgoing: VecDeque::new(),
            own_words: std::collections::HashSet::new(),
            finished: false,
        };
        let custom = |name: &str| ThreadEvent {
            seq: 1,
            thread_id: "t".into(),
            run_id: None,
            ts: String::new(),
            event: AgUiEvent::Custom {
                name: name.into(),
                value: json!({ "message_id": "m", "prompt": "typed text" }),
            },
        };
        for name in ["steer.failed", "steer.state"] {
            projection.project(&custom(name));
        }
        assert!(projection.outgoing.is_empty(), "{:?}", projection.outgoing);
        projection.project(&custom("other.marker"));
        assert_eq!(projection.outgoing.len(), 1);
    }

    #[tokio::test]
    async fn thread_events_emits_resync_when_cursor_is_ahead_of_newest() {
        let folder = super::super::fixture::TempDir::new("orbynd-stream-resync");
        let dir = folder.path().to_owned();
        let core = Arc::new(
            Core::open(orbyn_core::CoreConfig::new(
                dir.join("data"),
                "http://127.0.0.1:1".into(),
            ))
            .unwrap(),
        );
        let dir_str = dir.to_string_lossy().into_owned();
        let project = orbyn_core::crew::fixtures::project(&core, &dir_str, "p", false);
        let thread = orbyn_core::crew::fixtures::thread(
            &core,
            orbyn_core::crew::fixtures::ThreadSeed::new(&project.id, "t", "codex", &dir_str),
        );

        let state = crate::http::AppState {
            core,
            access: Arc::new(crate::Access::new("token", vec![], None)),
            remote: false,
            ui_dir: None,
            images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
        };
        let app = routes().with_state(state);
        let served = super::super::fixture::Server::start(app, folder);
        let mut response = reqwest::Client::new()
            .get(format!(
                "http://127.0.0.1:{}/api/threads/{}/events?after=99",
                served.port(),
                thread.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let chunk = tokio::time::timeout(Duration::from_secs(2), response.chunk())
            .await
            .expect("first SSE chunk arrives")
            .expect("chunk is ok")
            .expect("stream yields bytes");
        let text = String::from_utf8(chunk.to_vec()).unwrap();
        assert!(
            text.contains("event: resync"),
            "expected resync event: {text}"
        );
        assert!(
            text.contains("cursor_ahead"),
            "expected cursor_ahead: {text}"
        );
    }
}
