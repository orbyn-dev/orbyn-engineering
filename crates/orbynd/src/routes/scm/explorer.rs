//! The left explorer: a project's worktrees and a read-only look at their files. Core
//! decides what may be shown or changed; these handlers only route.

use std::collections::{BTreeSet, HashMap};
use std::convert::Infallible;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{delete, get, post};
use futures_util::{Stream, stream};
use orbyn_contracts::{ExplorerFileAction, ShellEvent};
use orbyn_core::CoreError;

use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER};

/// The file actions need the person key (`routes/classes.rs`, `docs/worker-token-isolation.md`): a process that holds only the
/// service token cannot write the person's files, so the route needs no Preview flag.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/explorer/events", get(events))
        .route("/api/projects/{id}/worktrees", get(worktrees))
        .route("/api/projects/{id}/worktrees/{worktree}/tree", get(tree))
        .route("/api/projects/{id}/worktrees/{worktree}/file", get(file))
        .route(
            "/api/projects/{id}/worktrees/{worktree}/file-actions",
            post(file_action),
        )
        .route(
            "/api/projects/{id}/worktrees/{worktree}",
            delete(remove_worktree),
        )
}

async fn file_action(
    State(state): State<AppState>,
    Path((id, worktree)): Path<(String, String)>,
    Query(query): Params,
    ApiJson(action): ApiJson<ExplorerFileAction>,
) -> ApiResult<impl IntoResponse> {
    if let Some(revision) = query.get("checkout_revision") {
        state
            .core
            .code_checkout(&id, &worktree, repo_id_of(&query), revision)
            .await?
            .file_action(action, LOCAL_USER)
            .await?;
    } else {
        if repo_id_of(&query).is_some() {
            return Err(
                CoreError::Invalid("Reopen the checkout before changing files.".into()).into(),
            );
        }
        state
            .core
            .explorer_file_action(&id, &worktree, &action, LOCAL_USER)
            .await?;
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// The explicit VCS `removeWorktree`: removes a linked worktree Orbyn made under the
/// project's sibling `<repo>-wt` root when no thread works in it. It is refused when
/// the worktree holds any modified, untracked or ignored file, since Git's own removal
/// deletes ignored files; commits and branches are never touched.
async fn remove_worktree(
    State(state): State<AppState>,
    Path((id, worktree)): Path<(String, String)>,
) -> ApiResult<axum::http::StatusCode> {
    state
        .core
        .remove_worktree(&id, &worktree, LOCAL_USER)
        .await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

type Params = Query<HashMap<String, String>>;

fn param<'a>(query: &'a HashMap<String, String>, name: &str) -> &'a str {
    query.get(name).map_or("", String::as_str)
}

/// `?refresh=1` or `?refresh=true` reads now instead of answering from what is kept.
fn refresh_of(query: &HashMap<String, String>) -> bool {
    matches!(query.get("refresh").map(String::as_str), Some("1" | "true"))
}

fn repo_id_of(query: &HashMap<String, String>) -> Option<String> {
    query
        .get("repo_id")
        .filter(|value| !value.is_empty())
        .cloned()
}

/// `?thread=<id>` names the thread asking, so a worktree another thread is running in
/// comes back read-only for it.
async fn worktrees(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Params,
) -> ApiResult<impl IntoResponse> {
    let thread = Some(param(&query, "thread")).filter(|thread| !thread.is_empty());
    let refresh = refresh_of(&query);
    Ok(Json(
        orbyn_core::in_repo(
            repo_id_of(&query),
            state.core.explorer_worktrees(&id, thread, refresh),
        )
        .await?,
    ))
}

/// `?path=` is a folder relative to the worktree, empty for its root; `?filter=` keeps
/// names containing it.
async fn tree(
    State(state): State<AppState>,
    Path((id, worktree)): Path<(String, String)>,
    Query(query): Params,
) -> ApiResult<impl IntoResponse> {
    let path = param(&query, "path");
    let filter = param(&query, "filter");
    let refresh = refresh_of(&query);
    if let Some(revision) = query.get("checkout_revision") {
        let checkout = state
            .core
            .code_checkout(&id, &worktree, repo_id_of(&query), revision)
            .await?;
        return Ok(Json(checkout.tree(path, filter, refresh).await?));
    }
    Ok(Json(
        orbyn_core::in_repo(
            repo_id_of(&query),
            state
                .core
                .explorer_tree(&id, &worktree, path, filter, refresh),
        )
        .await?,
    ))
}

async fn file(
    State(state): State<AppState>,
    Path((id, worktree)): Path<(String, String)>,
    Query(query): Params,
) -> ApiResult<impl IntoResponse> {
    let path = param(&query, "path");
    Ok(Json(
        orbyn_core::in_repo(
            repo_id_of(&query),
            state.core.explorer_file(&id, &worktree, path),
        )
        .await?,
    ))
}

/// The lease on the worktrees a client watches, and the hint it starts with: one `data_changed` per project, so a client catches up
/// after the watch became live (also after focus or a reconnect). It is the same hint as the shell event stream. Shared by
/// `GET /api/explorer/events` and the multiplexed stream's `explorer:` topic.
pub(super) async fn explorer_lease(
    core: &std::sync::Arc<orbyn_core::Core>,
    raw: &str,
) -> Result<
    (
        Vec<ShellEvent>,
        Vec<std::sync::Arc<orbyn_core::project::explorer::ExplorerWatch>>,
    ),
    CoreError,
> {
    let pairs = watch_pairs(raw)?;
    let watches = core.explorer_watch(&pairs).await?;
    let ready = pairs
        .into_iter()
        .map(|(project, _)| project)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|project| ShellEvent::DataChanged {
            what: format!("explorer:{project}"),
        })
        .collect();
    Ok((ready, watches))
}

/// The project and worktree id pairs of a watch request, as the explorer's own stream and the `vcs-branch:` topic read them.
pub(super) fn watch_pairs(raw: &str) -> Result<Vec<(String, String)>, CoreError> {
    if raw.len() > 8192 {
        return Err(CoreError::Invalid("Too many worktrees to watch.".into()));
    }
    serde_json::from_str(raw)
        .map_err(|_| CoreError::Invalid("Expected project and worktree id pairs.".into()))
}

/// This stream owns the leases; actual changes use the existing shell event channel.
async fn events(
    State(state): State<AppState>,
    Query(query): Params,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let (ready, watches) = explorer_lease(&state.core, param(&query, "worktrees")).await?;
    let frames = ready
        .into_iter()
        .map(|event| {
            Ok(Event::default()
                .json_data(event)
                .expect("a topic serializes"))
        })
        .collect::<Vec<Result<Event, Infallible>>>();
    let end = stream::unfold(watches, |watches| async move {
        futures_util::future::select_all(watches.iter().map(|watch| Box::pin(watch.stopped())))
            .await;
        None::<(Result<Event, Infallible>, _)>
    });
    use futures_util::StreamExt;
    Ok(Sse::new(stream::iter(frames).chain(end)).keep_alive(KeepAlive::default()))
}
