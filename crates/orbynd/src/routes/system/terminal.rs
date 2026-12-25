//! `GET /ws/terminal/:thread_id`: binary in and out; a JSON text frame
//! `{cols,rows}` resizes. Trust is checked before the socket upgrades. The same
//! with `/:terminal` attaches to a named terminal, and `?observe=true` watches
//! one without being able to type or resize. Both routes need the person key (`routes/classes.rs`): a browser cannot set a
//! header on a socket and the key must not be in the URL, so the page offers it as the subprotocol `orbyn.person.<key>`
//! beside `orbyn.v1`, and the upgrade answers `orbyn.v1` only (never the key).

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use axum::extract::{Path, Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use futures_util::{SinkExt, Stream, StreamExt, stream};
use orbyn_contracts::{
    CommandOutputEvent, OpenConsole, OpenTerminal, RenameTerminal, RunScript,
    TerminalAttentionOpen, TerminalScrollback,
};
use orbyn_core::host::terminal::{
    MAIN_TERMINAL, PtyChunk, PtyOutputState, PtySession, PtySpec, TerminalLabel, default_shell,
};
use orbyn_core::{CoreError, util::new_id};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use crate::http::access::SOCKET_PROTOCOL;
use crate::http::{ApiFailure, ApiJson, ApiResult, AppState, LOCAL_USER};

pub fn routes() -> Router<AppState> {
    let term = "/api/threads/{id}/terminals/{terminal}";
    Router::new()
        .route("/ws/terminal/{thread_id}", get(terminal))
        .route("/ws/terminal/{thread_id}/{terminal}", get(attach))
        .route("/api/threads/{id}/terminals", get(list).post(open))
        .route("/api/threads/{id}/terminal-attention", get(attention))
        .route(&format!("{term}/answer"), post(answer))
        .route("/api/threads/{id}/console", post(console))
        .route(term, patch(rename).delete(close))
        .route(&format!("{term}/scrollback"), get(scrollback).delete(clear))
        .route(&format!("{term}/output/events"), get(output_events))
        .route("/api/threads/{id}/scripts", get(scripts).post(run_script))
}

/// A shell with no client attached survives this long, for reconnects.
const IDLE_SHELL: Duration = Duration::from_secs(60);
const EXIT_CODE_GRACE: Duration = Duration::from_millis(50);
const SNAPSHOT_CHUNK: usize = 64 * 1024;
const OUTPUT_KEEP_ALIVE: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
struct Resize {
    cols: u16,
    rows: u16,
}

type App = State<AppState>;
type IdPath = Path<String>;
type TermPath = Path<(String, String)>;
type QueryMap = Query<HashMap<String, String>>;

fn flag(query: &HashMap<String, String>, key: &str) -> bool {
    query.get(key).is_some_and(|v| v == "true")
}

fn named_session(state: &AppState, thread_id: &str, id: &str) -> ApiResult<Arc<PtySession>> {
    let terminals = &state.core.terminals;
    terminals.named(thread_id, id).ok_or_else(not_found)
}

fn shell_spec(cwd: String, cols: Option<u16>, rows: Option<u16>) -> PtySpec {
    let (cols, rows) = clamp_size(cols.unwrap_or(120), rows.unwrap_or(32));
    PtySpec {
        program: default_shell(),
        args: Vec::new(),
        cwd: cwd.into(),
        cols,
        rows,
        engine: false,
    }
}

pub async fn terminal(
    State(state): App,
    Path(thread_id): IdPath,
    Query(query): QueryMap,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    let thread = trusted_thread(&state, &thread_id)?;
    let (observe, browser) = (flag(&query, "observe"), flag(&query, "browser"));
    let session = match state.core.terminals.session(&thread_id) {
        Some(session) => session,
        None if observe => return Err(not_found()),
        None => {
            let detail = json!({ "managed": false });
            let core = &state.core;
            core.record_user_audit(LOCAL_USER, "terminal.open", &thread.cwd, &thread_id, detail)?;
            core.terminals
                .open_main(&thread_id, shell_spec(thread.cwd, None, None), browser)?
        }
    };
    let terminal = MAIN_TERMINAL.to_owned();
    let options = (observe, browser);
    Ok(upgrade
        .protocols([SOCKET_PROTOCOL])
        .on_upgrade(move |socket| {
            serve(state, thread_id, terminal, session, socket, options, None)
        }))
}

fn trusted_thread(state: &AppState, id: &str) -> ApiResult<orbyn_contracts::Thread> {
    let thread = state.core.thread(id)?;
    if !state.core.project(&thread.project_id)?.trusted {
        return Err(CoreError::FolderUntrusted.into());
    }
    Ok(thread)
}

fn not_found() -> ApiFailure {
    CoreError::NotFound("terminal".into()).into()
}

pub async fn attach(
    State(state): App,
    Path((thread_id, terminal)): TermPath,
    Query(query): QueryMap,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    trusted_thread(&state, &thread_id)?;
    let session = named_session(&state, &thread_id, &terminal)?;
    let options = (flag(&query, "observe"), flag(&query, "browser"));
    Ok(upgrade
        .protocols([SOCKET_PROTOCOL])
        .on_upgrade(move |socket| {
            serve(state, thread_id, terminal, session, socket, options, None)
        }))
}

pub async fn list(State(state): App, Path(id): IdPath) -> ApiResult<impl IntoResponse> {
    state.core.thread(&id)?;
    Ok(Json(state.core.terminals.list(&id)))
}

/// `GET /api/threads/:id/terminal-attention`: the engine consoles waiting for the
/// person now, from the in-memory registry. Local: the same redacted values the
/// thread's log already carries.
pub async fn attention(State(state): App, Path(id): IdPath) -> ApiResult<impl IntoResponse> {
    let items = state.core.terminal_attention(&id)?;
    Ok(Json(TerminalAttentionOpen { items }))
}

/// `POST /api/threads/:id/terminals/:terminal/answer`: the person's answer to one waiting item,
/// typed into that terminal for them. Person class; a secret is never answered here, and the text
/// is written, never kept.
pub async fn answer(
    State(state): App,
    Path((id, terminal)): TermPath,
    ApiJson(body): ApiJson<orbyn_contracts::TerminalAttentionAnswer>,
) -> ApiResult<impl IntoResponse> {
    trusted_thread(&state, &id)?;
    let core = &state.core;
    core.answer_terminal_attention(&id, &terminal, &body, LOCAL_USER)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn open(
    State(state): App,
    Path(id): IdPath,
    Query(query): QueryMap,
    ApiJson(body): ApiJson<OpenTerminal>,
) -> ApiResult<impl IntoResponse> {
    let thread = trusted_thread(&state, &id)?;
    let core = &state.core;
    let group = match body.split_of.as_deref() {
        Some(other) => Some(core.terminals.group_of(&id, other).ok_or_else(not_found)?),
        None => None,
    };
    let terminal = new_id();
    let detail = json!({ "managed": false, "terminal": terminal });
    core.record_user_audit(LOCAL_USER, "terminal.open", &thread.cwd, &id, detail)?;
    let label = TerminalLabel {
        title: body.title,
        group,
        direction: body.direction,
        script: None,
    };
    let spec = shell_spec(thread.cwd, body.cols, body.rows);
    let browser = flag(&query, "browser");
    let terms = &core.terminals;
    let info = terms.open_named_shell(&id, &terminal, label, spec, None, browser)?;
    Ok((StatusCode::CREATED, Json(info)))
}

/// The engine's own CLI resumed on this thread's session, in a terminal of its own.
pub async fn console(
    State(state): App,
    Path(id): IdPath,
    ApiJson(body): ApiJson<OpenConsole>,
) -> ApiResult<impl IntoResponse> {
    trusted_thread(&state, &id)?;
    let size = clamp_size(body.cols.unwrap_or(120), body.rows.unwrap_or(32));
    let core = &state.core;
    let info = core.open_engine_console(&id, size, LOCAL_USER).await?;
    Ok((StatusCode::CREATED, Json(info)))
}

pub async fn rename(
    State(state): App,
    Path((id, terminal)): TermPath,
    ApiJson(body): ApiJson<RenameTerminal>,
) -> ApiResult<impl IntoResponse> {
    let info = state.core.terminals.rename(&id, &terminal, &body.title)?;
    Ok(Json(info))
}

pub async fn close(State(state): App, Path((id, terminal)): TermPath) -> ApiResult<StatusCode> {
    state.core.terminals.close_one(&id, &terminal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn scrollback(
    State(state): App,
    Path((id, terminal)): TermPath,
) -> ApiResult<impl IntoResponse> {
    let session = named_session(&state, &id, &terminal)?;
    let text = String::from_utf8_lossy(&session.scrollback()).into_owned();
    Ok(Json(TerminalScrollback { text }))
}

/// `GET /api/threads/:id/terminals/:terminal/output/events`: a read-only subscription
/// to one terminal's output, for a client that runs a command and reads what it prints.
/// It sends the retained output first, then each chunk as the PTY broadcasts it, and
/// ends with `ended` when the terminal's output ends. The terminal socket stays the
/// interactive transport; this one is one way, pushes on its own and ends by itself.
pub async fn output_events(
    State(state): App,
    Path((thread_id, terminal)): TermPath,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    state.core.thread(&thread_id)?;
    let session = named_session(&state, &thread_id, &terminal)?;
    // Taken under the scrollback lock with the receiver, so no output falls between the
    // retained frames and the live ones.
    let (scrollback, output) = session.attach();
    let frames = OutputFrames {
        output_state: session.output_state(),
        session,
        output,
        pending: snapshot_frames(&scrollback),
        text: TextCarry::default(),
        done: false,
    };
    let frames = stream::unfold(frames, |mut frames| async move {
        let event = frames.next_frame().await?;
        let frame = Event::default().json_data(&event).ok()?;
        Some((Ok::<_, Infallible>(frame), frames))
    });
    Ok(Sse::new(frames).keep_alive(KeepAlive::new().interval(OUTPUT_KEEP_ALIVE)))
}

/// The output subscription's state: what it has not sent yet, what it has decoded so far,
/// and whether the output has ended.
struct OutputFrames {
    session: Arc<PtySession>,
    output: tokio::sync::broadcast::Receiver<PtyChunk>,
    output_state: tokio::sync::watch::Receiver<PtyOutputState>,
    pending: VecDeque<CommandOutputEvent>,
    text: TextCarry,
    done: bool,
}

impl OutputFrames {
    /// The next frame. Output is pushed: this waits on the PTY broadcast, it never asks
    /// the terminal for a new read.
    async fn next_frame(&mut self) -> Option<CommandOutputEvent> {
        loop {
            if let Some(frame) = self.pending.pop_front() {
                return Some(frame);
            }
            if self.done {
                return None;
            }
            match next_output(&mut self.output, &mut self.output_state).await {
                Ok(Some(bytes)) => {
                    let text = self.text.push(&bytes);
                    if !text.is_empty() {
                        return Some(CommandOutputEvent::Chunk { text });
                    }
                }
                Ok(None) | Err(RecvError::Closed) => {
                    self.done = true;
                    // A character split at the end has no next bytes, so it reads lossily.
                    let tail = self.text.finish();
                    let exit_code = self.session.exit_code();
                    let ended = CommandOutputEvent::Ended { exit_code };
                    if tail.is_empty() {
                        return Some(ended);
                    }
                    self.pending.push_back(ended);
                    return Some(CommandOutputEvent::Chunk { text: tail });
                }
                Err(RecvError::Lagged(dropped)) => {
                    // Chunks were dropped, so the order a client sees would have a hole;
                    // end the stream and let it connect again for the retained output.
                    self.done = true;
                    return Some(CommandOutputEvent::Overflow { dropped });
                }
            }
        }
    }
}

/// The retained output as snapshot frames, cut so one large scrollback is not one frame.
fn snapshot_frames(scrollback: &[u8]) -> VecDeque<CommandOutputEvent> {
    let mut text = TextCarry::default();
    let mut frames: VecDeque<_> = scrollback
        .chunks(SNAPSHOT_CHUNK)
        .map(|chunk| text.push(chunk))
        .filter(|decoded| !decoded.is_empty())
        .map(|text| CommandOutputEvent::Snapshot { text })
        .collect();
    let tail = text.finish();
    if !tail.is_empty() {
        frames.push_back(CommandOutputEvent::Snapshot { text: tail });
    }
    frames
}

/// PTY output read as UTF-8 across chunk boundaries: a character split between two
/// reads waits for its next bytes, and bytes that are not text read as U+FFFD, the same
/// as `TerminalScrollback.text`.
#[derive(Default)]
struct TextCarry(Vec<u8>);

impl TextCarry {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.0.extend_from_slice(bytes);
        let mut text = String::new();
        loop {
            let error = match std::str::from_utf8(&self.0) {
                Ok(valid) => {
                    text.push_str(valid);
                    self.0.clear();
                    return text;
                }
                Err(error) => error,
            };
            let valid = error.valid_up_to();
            if let Ok(part) = std::str::from_utf8(&self.0[..valid]) {
                text.push_str(part);
            }
            let Some(len) = error.error_len() else {
                self.0.drain(..valid);
                return text;
            };
            text.push(char::REPLACEMENT_CHARACTER);
            self.0.drain(..valid + len);
        }
    }

    /// What was left when the output ended, read the same lossy way.
    fn finish(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.0)).into_owned()
    }
}

pub async fn clear(State(state): App, Path((id, terminal)): TermPath) -> ApiResult<StatusCode> {
    named_session(&state, &id, &terminal)?.clear();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn scripts(State(state): App, Path(id): IdPath) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.project_file(&id)?))
}

pub async fn run_script(
    State(state): App,
    Path(id): IdPath,
    ApiJson(body): ApiJson<RunScript>,
) -> ApiResult<impl IntoResponse> {
    let terminal = match (body.name.as_deref(), body.id.as_deref()) {
        (Some(name), None) => state.core.run_script(&id, name, LOCAL_USER)?,
        (None, Some(action)) => state.core.run_script_by_id(&id, action, LOCAL_USER)?,
        _ => return Err(CoreError::Invalid("Choose one saved action ID or name.".into()).into()),
    };
    Ok((StatusCode::CREATED, Json(terminal)))
}

pub(super) async fn serve(
    state: AppState,
    thread_id: String,
    terminal: String,
    session: Arc<PtySession>,
    socket: WebSocket,
    (observe, browser): (bool, bool),
    checkout: Option<orbyn_core::project::explorer::CodeCheckout>,
) {
    let (mut sender, mut receiver) = socket.split();
    let checkout = checkout.map(Arc::new);
    let owner = session.browser_owner(!observe && checkout.is_none(), browser);
    let mut launch = Box::pin(owner.next_url());
    let (scrollback, mut output) = session.attach();
    let mut output_state = session.output_state();
    if !scrollback.is_empty() && !send_bytes(&mut sender, scrollback).await {
        return;
    }
    loop {
        tokio::select! {
            url = &mut launch => {
                launch = Box::pin(owner.next_url());
                if !input_allowed(observe, session.is_alive(), *output_state.borrow())
                    || !state.core.terminals.named(&thread_id, &terminal).is_some_and(|s| Arc::ptr_eq(&s, &session))
                    || !trusted_thread(&state, &thread_id).is_ok_and(|t| t.lifecycle.and_then(|l| l.archived_at).is_none()) {
                    continue;
                }
                let frame = json!({"type":"browser.open", "url":url, "threadId":thread_id, "terminalId":terminal});
                if sender.send(Message::Text(frame.to_string().into())).await.is_err() { break; }
            }
            chunk = next_output(&mut output, &mut output_state) => match chunk {
                Ok(Some(bytes)) => if !send_bytes(&mut sender, bytes).await { break; },
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, thread_id, terminal, "terminal viewer lagged behind PTY output");
                    if !send_bytes(&mut sender, lag_notice(skipped)).await { break; }
                }
                Ok(None) | Err(RecvError::Closed) => {
                    let state = *output_state.borrow();
                    let code = resolve_exit_code(&session, state).await;
                    let _ = sender.send(Message::Close(Some(exit_close_frame(code)))).await;
                    break;
                }
            },
            message = receiver.next() => match message {
                Some(Ok(Message::Binary(_) | Message::Text(_)))
                    if !input_allowed(observe, session.is_alive(), *output_state.borrow()) => {}
                Some(Ok(Message::Binary(bytes))) => {
                    if !checkout_input_allowed(checkout.as_ref()).await {
                        let reason = Utf8Bytes::from_static("checkout_locked");
                        let _ = sender.send(Message::Close(Some(CloseFrame { code: 4003, reason }))).await;
                        break;
                    }
                    if session.write(&bytes).is_err() { break; }
                }
                Some(Ok(Message::Text(text))) => apply_resize(&session, &text),
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    drop(output);
    // Named terminals stay until closed, or until their thread settles.
    if terminal == MAIN_TERMINAL && !observe {
        tokio::spawn(reap_if_idle(state, thread_id, session));
    }
}

/// Closes a plain shell nobody came back to. A terminal-tier run owns its PTY and
/// ends it through the run, so it is left alone.
async fn reap_if_idle(state: AppState, thread_id: String, session: Arc<PtySession>) {
    tokio::time::sleep(IDLE_SHELL).await;
    let core = &state.core;
    let running = core
        .thread(&thread_id)
        .is_ok_and(|t| t.active_run.is_some());
    if session.attached_clients() == 0 && !running {
        let _ = core.terminals.close_one(&thread_id, MAIN_TERMINAL);
    }
}

async fn send_bytes(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    bytes: Vec<u8>,
) -> bool {
    sender.send(Message::Binary(bytes.into())).await.is_ok()
}

fn clamp_size(cols: u16, rows: u16) -> (u16, u16) {
    (cols.clamp(1, 1000), rows.clamp(1, 1000))
}

fn apply_resize(session: &PtySession, text: &str) {
    match serde_json::from_str::<Resize>(text) {
        Ok(size) => {
            let (cols, rows) = clamp_size(size.cols, size.rows);
            if let Err(error) = session.resize(cols, rows) {
                tracing::debug!(%error, "resize failed");
            }
        }
        Err(error) => tracing::debug!(%error, "ignoring malformed terminal text frame"),
    }
}

fn lag_notice(skipped: u64) -> Vec<u8> {
    format!("\r\n\x1b[2m[output truncated: {skipped} chunks skipped]\x1b[0m\r\n").into_bytes()
}

fn exit_close_frame(exit_code: Option<i32>) -> CloseFrame {
    let reason = exit_code.map_or_else(
        || Utf8Bytes::from_static("exited"),
        |code| Utf8Bytes::from(format!("exited:{code}")),
    );
    CloseFrame { code: 1000, reason }
}

async fn resolve_exit_code(session: &PtySession, state: PtyOutputState) -> Option<i32> {
    if session.exit_code().is_some() || state != PtyOutputState::Ended {
        return session.exit_code();
    }
    let mut exited = session.exited();
    let _ = tokio::time::timeout(EXIT_CODE_GRACE, exited.wait_for(Option::is_some)).await;
    session.exit_code()
}

async fn checkout_input_allowed(
    checkout: Option<&Arc<orbyn_core::project::explorer::CodeCheckout>>,
) -> bool {
    let Some(root) = checkout else {
        return true;
    };
    let root = Arc::clone(root);
    tokio::task::spawn_blocking(move || root.allow_terminal_input().is_ok())
        .await
        .unwrap_or(false)
}

type OutputChunk = std::result::Result<Option<Vec<u8>>, RecvError>;

async fn next_output(
    output: &mut tokio::sync::broadcast::Receiver<PtyChunk>,
    state: &mut tokio::sync::watch::Receiver<PtyOutputState>,
) -> OutputChunk {
    loop {
        match *state.borrow() {
            PtyOutputState::Closed => return Ok(None),
            PtyOutputState::Ended => return queued_output(output),
            PtyOutputState::Reading => {}
        }
        tokio::select! {
            chunk = output.recv() => return chunk.map(|chunk| Some(chunk.into_bytes())),
            changed = state.changed() => if changed.is_err() { return queued_output(output); },
        }
    }
}

fn queued_output(output: &mut tokio::sync::broadcast::Receiver<PtyChunk>) -> OutputChunk {
    match output.try_recv() {
        Ok(chunk) => Ok(Some(chunk.into_bytes())),
        Err(TryRecvError::Lagged(count)) => Err(RecvError::Lagged(count)),
        Err(TryRecvError::Empty | TryRecvError::Closed) => Ok(None),
    }
}

fn input_allowed(observe: bool, child_alive: bool, output_state: PtyOutputState) -> bool {
    !observe && child_alive && output_state == PtyOutputState::Reading
}

#[cfg(test)]
#[path = "terminal/tests.rs"]
mod tests;
