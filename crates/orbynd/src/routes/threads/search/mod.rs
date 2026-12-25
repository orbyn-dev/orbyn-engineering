//! Paged message searches, with one blocking worker per page.
use crate::http::{ApiResult, AppState};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::{
    Json,
    extract::{Query, State},
    response::IntoResponse,
};
use futures_util::{Stream, stream};
use orbyn_contracts::MessageSearchEvent;
use orbyn_core::Core;
use orbyn_core::conversation::search::{SearchCursor, SearchScope};
use serde::Deserialize;
use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

/// How many messages one page of a streamed search reads.
const SEARCH_PAGE: usize = 200;
const SEARCH_KEEP_ALIVE: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
pub(super) struct MessageSearchQuery {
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

pub(super) async fn search_messages(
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

pub(super) async fn search_messages_stream(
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
