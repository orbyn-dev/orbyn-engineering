//! Threads: create, read, change, move and delete, their messages and items, and the preparation of a thread's checkout.

mod handoff;
mod restore;

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::{Stream, stream};
use orbyn_contracts::{
    AdoptScratch, BatchThreads, ContinueSessionPlan, CreateThread, DelegateTask, ForkThread,
    MessageSearchEvent, MoveThread, ReorderThreads, RetryPreparation, SwitchEngine,
    UpdateSessionPlan, UpdateThread,
};
use orbyn_core::Core;
use orbyn_core::conversation::search::{SearchCursor, SearchScope};
use serde::Deserialize;

use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER, etag};
/// How many messages one page of a streamed search reads.
const SEARCH_PAGE: usize = 200;
const SEARCH_KEEP_ALIVE: Duration = Duration::from_secs(15);

pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(handoff::routes())
        .merge(restore::routes())
        .route("/api/threads/{id}/project", post(move_thread))
        .route("/api/threads/{id}/adopt", post(adopt_scratch))
        .route("/api/threads", get(list_threads).post(create_thread))
        .route(
            "/api/threads/{id}",
            get(get_thread).patch(update_thread).delete(delete_thread),
        )
        .route("/api/threads/{id}/family", get(thread_family))
        .route("/api/threads/{id}/items", get(list_items))
        .route("/api/threads/{id}/messages", get(thread_messages))
        .route("/api/threads/{id}/earlier", get(earlier_messages))
        .route("/api/threads/{id}/export", get(export_transcript))
        .route("/api/threads/import", post(import_transcript))
        .route("/api/threads/{id}/transcripts", post(attach_transcript))
        .route("/api/threads/{id}/items/{item}", get(get_item))
        .route(
            "/api/threads/{id}/session-plan",
            get(session_plan).post(update_session_plan),
        )
        .route(
            "/api/threads/{id}/session-plan/assignments",
            get(session_plan_assignments),
        )
        .route(
            "/api/threads/{id}/session-plan/continue",
            post(continue_session_plan),
        )
        .route(
            "/api/threads/{id}/session-plan/continuations",
            get(session_plan_continuations),
        )
        .route(
            "/api/threads/{id}/session-plan/history",
            get(session_plan_history),
        )
        .route("/api/threads/{id}/usage", get(thread_usage))
        .route("/api/threads/{id}/fork", post(fork_thread))
        .route("/api/threads/{id}/bring-back", post(bring_back))
        .route("/api/threads/{id}/restart-session", post(restart_session))
        .route(
            "/api/threads/{id}/runs/{run}/recover-session",
            post(recover_writer_session),
        )
        .route("/api/threads/{id}/switch-engine", post(switch_engine))
        .route("/api/threads/order", post(reorder_threads))
        .route("/api/threads/{id}/title", post(regenerate_title))
        .route("/api/threads/{id}/delegate", post(delegate))
        .route(
            "/api/threads/{id}/background-tasks/{task_id}/stop",
            post(stop_background_task),
        )
        .route("/api/threads/batch", post(batch_threads))
        .route("/api/threads/{id}/setup", get(thread_setup))
        .route("/api/threads/{id}/setup/cancel", post(cancel_setup))
        .route("/api/threads/{id}/preparation", get(preparation_retry))
        .route(
            "/api/threads/{id}/preparation/retry",
            post(retry_preparation),
        )
        .route("/api/search/messages", get(search_messages))
        .route("/api/search/messages/events", get(search_messages_stream))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoverWriterSession {
    fresh: bool,
}

async fn recover_writer_session(
    State(state): State<AppState>,
    Path((id, run)): Path<(String, String)>,
    ApiJson(body): ApiJson<RecoverWriterSession>,
) -> ApiResult<impl IntoResponse> {
    state
        .core
        .check_turn(&id, &orbyn_contracts::ModelSelection::default())
        .await?;
    let recovered = state
        .core
        .runs
        .recover_writer_session(&id, &run, body.fresh, LOCAL_USER)?;
    Ok((StatusCode::ACCEPTED, Json(recovered)))
}

async fn move_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<MoveThread>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.move_thread(&id, body.project_id.as_deref())?,
    ))
}

async fn adopt_scratch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<AdoptScratch>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.adopt_scratch(&id, body.name.as_deref())?))
}

async fn stop_background_task(
    State(state): State<AppState>,
    Path((id, task_id)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    state.core.stop_background_task(&id, &task_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ThreadsQuery {
    project_id: Option<String>,
    archived: Option<bool>,
}

async fn list_threads(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ThreadsQuery>,
) -> ApiResult<Response> {
    crate::http::blocking_read(move || {
        etag::list_threads(&state.core, &headers, q.project_id.as_deref(), q.archived)
    })
    .await?
}

async fn create_thread(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<CreateThread>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(state.core.create_thread(body).await?),
    ))
}

async fn get_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.thread(&id)?))
}

/// A thread's whole family: the topmost thread and everything below it.
async fn thread_family(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.thread_family(&id)?))
}

async fn delete_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state
        .core
        .delete_thread_and_worktrees(&id, LOCAL_USER)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(patch): ApiJson<UpdateThread>,
) -> ApiResult<impl IntoResponse> {
    // Stopping a lead's live Crew tasks is the person's own, confirmed `POST /api/crew/lead/{thread_id}/close`: this route is
    // not a Person route, so a settle or archive here never cancels a task.
    Ok(Json(state.core.update_thread(&id, &patch, LOCAL_USER)?))
}

async fn regenerate_title(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.regenerate_title(&id, LOCAL_USER).await?))
}

async fn reorder_threads(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<ReorderThreads>,
) -> ApiResult<StatusCode> {
    state.core.reorder_threads(&body.ids)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_items(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    crate::http::blocking_read(move || {
        state.core.thread(&id)?;
        Ok(Json(state.core.thread_items(&id, 500)?))
    })
    .await?
}

async fn get_item(
    State(state): State<AppState>,
    Path((id, item)): Path<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.thread_item(&id, &item)?))
}

async fn session_plan(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.session_plan(&id)?))
}

async fn session_plan_assignments(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state.core.crew_preview_state()?;
    Ok(Json(state.core.session_plan_assignments(&id)?))
}

async fn continue_session_plan(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ContinueSessionPlan>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.continue_session_plan(&id, &body)?))
}

async fn session_plan_continuations(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.session_plan_continuations(&id)?))
}

async fn session_plan_history(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.session_plan_history(&id)?))
}

async fn update_session_plan(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<UpdateSessionPlan>,
) -> ApiResult<impl IntoResponse> {
    let updated = state.core.update_session_plan(&id, &body)?;
    state.core.notify_session_plan_changed(&id);
    Ok(Json(updated))
}

async fn thread_usage(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.thread_usage(&id)?))
}

async fn delegate(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DelegateTask>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(state.core.delegate(&id, &body, LOCAL_USER)?),
    ))
}

async fn batch_threads(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<BatchThreads>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.batch_threads(body.threads).await?))
}

/// The thread's worktree setup action and where it stands, or `null`.
async fn thread_setup(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.thread_setup(&id)?))
}

/// Stops the thread's setup action. A setup that already ended is not an error;
/// a thread whose checkout ran no setup is `404`.
async fn cancel_setup(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.cancel_setup(&id, LOCAL_USER)?))
}

async fn preparation_retry(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state
            .core
            .preparation_retry_run(&id)?
            .map(|run_id| RetryPreparation { run_id }),
    ))
}

async fn retry_preparation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<RetryPreparation>,
) -> ApiResult<impl IntoResponse> {
    let run = state
        .core
        .retry_preparation(&id, &body.run_id, LOCAL_USER)
        .await?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[derive(Deserialize)]
struct MessageSearchQuery {
    q: String,
    project_id: Option<String>,
    thread_id: Option<String>,
    limit: Option<usize>,
    archived: Option<bool>,
}

impl MessageSearchQuery {
    fn scope(&self) -> SearchScope {
        SearchScope {
            project_id: self.project_id.clone(),
            thread_id: self.thread_id.clone(),
            archived: self.archived.unwrap_or(false),
            limit: self.limit,
        }
    }
}

async fn search_messages(
    State(state): State<AppState>,
    Query(query): Query<MessageSearchQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        crate::http::blocking_read(move || state.core.search_messages(&query.q, &query.scope()))
            .await??,
    ))
}

/// The matches of one search, newest first, sent while the read runs: the same order
/// and the same flags as `GET /api/search/messages`, but a client can draw them as
/// they are found and stop reading early.
struct SearchFrames {
    core: Arc<Core>,
    query: String,
    scope: SearchScope,
    cursor: SearchCursor,
    pending: VecDeque<MessageSearchEvent>,
    words: Vec<String>,
    too_short: bool,
    finished: bool,
}

impl SearchFrames {
    /// The next frame: hits in read order, then one `done` (or a `failed` if the read
    /// broke after some hits), then `None`.
    async fn next_frame(&mut self) -> Option<MessageSearchEvent> {
        loop {
            if let Some(frame) = self.pending.pop_front() {
                return Some(frame);
            }
            if self.finished {
                return None;
            }
            if self.cursor.done() {
                self.finished = true;
                return Some(MessageSearchEvent::Done {
                    words: std::mem::take(&mut self.words),
                    too_short: self.too_short,
                    truncated: self.cursor.truncated(),
                });
            }
            let core = self.core.clone();
            let query = self.query.clone();
            let scope = self.scope.clone();
            let mut cursor = std::mem::take(&mut self.cursor);
            let read = crate::http::blocking_read(move || {
                let page = core.search_messages_page(&query, &scope, &mut cursor, SEARCH_PAGE)?;
                Ok((cursor, page))
            })
            .await;
            match read.and_then(|page| page) {
                Ok((cursor, page)) => {
                    self.cursor = cursor;
                    self.words = page.words;
                    self.too_short = page.too_short;
                    self.pending.extend(
                        page.hits
                            .into_iter()
                            .map(|hit| MessageSearchEvent::Hit { hit }),
                    );
                }
                Err(error) => {
                    self.finished = true;
                    return Some(MessageSearchEvent::Failed {
                        code: error.code().to_owned(),
                        message: error.public_message(),
                    });
                }
            }
        }
    }
}

async fn search_messages_stream(
    State(state): State<AppState>,
    Query(query): Query<MessageSearchQuery>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let scope = query.scope();
    let mut cursor = SearchCursor::default();
    // The first page is read here, so a query the whole read refuses is a `400` rather
    // than a stream that opens and fails.
    let core = state.core.clone();
    let (cursor, first, scope, query) = crate::http::blocking_read(move || {
        let page = core.search_messages_page(&query.q, &scope, &mut cursor, SEARCH_PAGE);
        (cursor, page, scope, query)
    })
    .await?;
    let first = first?;
    let frames = SearchFrames {
        core: state.core.clone(),
        query: query.q,
        scope,
        cursor,
        pending: first
            .hits
            .into_iter()
            .map(|hit| MessageSearchEvent::Hit { hit })
            .collect(),
        words: first.words,
        too_short: first.too_short,
        finished: false,
    };
    let frames = stream::unfold(frames, |mut frames| async move {
        let event = frames.next_frame().await?;
        let frame = Event::default().json_data(&event).ok()?;
        Some((Ok::<_, Infallible>(frame), frames))
    });
    Ok(Sse::new(frames).keep_alive(KeepAlive::new().interval(SEARCH_KEEP_ALIVE)))
}

#[derive(Deserialize)]
struct MessagesQuery {
    limit: Option<usize>,
}

async fn thread_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<MessagesQuery>,
) -> ApiResult<impl IntoResponse> {
    let limit = query.limit.unwrap_or(200);
    Ok(Json(state.core.thread_messages(&id, limit)?))
}

async fn fork_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ForkThread>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(state.core.fork_thread(&id, &body, LOCAL_USER).await?),
    ))
}

async fn restart_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state.core.restart_session(&id, LOCAL_USER)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn bring_back(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    state.core.bring_back(&id, LOCAL_USER)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn switch_engine(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<SwitchEngine>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.switch_engine(&id, &body, LOCAL_USER)?))
}

#[derive(Deserialize)]
struct EarlierQuery {
    before: Option<String>,
}

/// The messages an imported thread had before it was imported, read from the engine's own
/// session file. Read only: no thread event, no provider write and no path from the request.
async fn earlier_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<EarlierQuery>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.earlier_messages(&id, query.before.as_deref())?,
    ))
}

#[derive(Deserialize)]
struct ImportQuery {
    project_id: String,
    engine: Option<String>,
    dry_run: Option<bool>,
}

/// The transcript document. The client saves it; the service writes no file and takes no path.
async fn export_transcript(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.export_transcript(&id)?))
}

/// The file as the client read it from a file the person picked, as raw bytes. Core refuses over 2 MiB and drops a bad entry on
/// its own; `?name=` is a label the service does not read.
async fn import_transcript(
    State(state): State<AppState>,
    Query(query): Query<ImportQuery>,
    body: axum::body::Bytes,
) -> ApiResult<impl IntoResponse> {
    let answer = state
        .core
        .import_transcript(
            &body,
            &query.project_id,
            query.engine.as_deref(),
            query.dry_run.unwrap_or(false),
        )
        .await?;
    let status = if answer.dry_run {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(answer)))
}

#[derive(Deserialize)]
struct AttachQuery {
    dry_run: Option<bool>,
}

/// The file as the client read it, as raw bytes; Core stores its text rendering as an attachment of the thread and changes
/// nothing else. `201` with the attachment, `200` for a dry run.
async fn attach_transcript(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<AttachQuery>,
    body: axum::body::Bytes,
) -> ApiResult<impl IntoResponse> {
    let answer = state
        .core
        .attach_transcript(&id, &body, query.dry_run.unwrap_or(false))?;
    let status = if answer.dry_run {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(answer)))
}
