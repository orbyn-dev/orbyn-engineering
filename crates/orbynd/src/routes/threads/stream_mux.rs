//! One stream per window (`GET /api/stream`), with the topics subscribed by plain POSTs (docs/architecture.md, "One stream per window").
//!
//! A browser allows six HTTP/1.1 connections per origin, shared by every window, and each window held one long-lived stream per
//! topic. Here a window holds one, and each topic is fed by the same source its separate route reads (`routes/stream.rs`,
//! `routes/explorer.rs`), so a topic sends exactly what the old route sends. The old routes stay. Local class, like them: reads only.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use futures_util::{Stream, StreamExt, stream};
use orbyn_core::account::{APPROVAL_POLL, APPROVAL_REQUESTS_POLL};
use orbyn_core::{Core, CoreError};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::engines::redacted;
use super::explorer::{explorer_lease, watch_pairs};
use super::stream::{engine_update_stream, environment_stream, follower, shell_stream};
use super::usage::scan_progress_stream;
use crate::http::mux::{Body, Hub, Out};
use crate::http::{ApiFailure, ApiJson, ApiResult, AppState};

#[path = "stream_mux/account.rs"]
mod account;

/// The version `GET /api/info` advertises as `stream`.
pub const VERSION: u8 = 1;
const KEEP_ALIVE: Duration = Duration::from_secs(15);
const MAX_TOPIC_CHARS: usize = 8192 + 16;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/stream", get(open))
        .route("/api/stream/connections", get(connections))
        .route("/api/stream/{id}/subscribe", post(subscribe))
        .route("/api/stream/{id}/unsubscribe", post(unsubscribe))
}

/// Who holds a stream: the credential `require_auth` accepted for this request (`Access::credential_id`).
fn principal(state: &AppState, headers: &HeaderMap) -> Result<String, CoreError> {
    state
        .access
        .credential_id(headers)
        .ok_or_else(|| CoreError::Gone("That stream has ended. Open the stream again.".into()))
}

enum Topic {
    Environment,
    Shell,
    ShellAuxiliary,
    EngineUpdates,
    UsageScan,
    EngineHost,
    AccountApproval,
    AccountApprovals,
    Thread(String),
    CrewChannel(String),
    Explorer(String),
    VcsBranch(String),
    VcsStatus(String),
    Setup(String),
}

impl Topic {
    fn parse(raw: &str) -> Result<Self, CoreError> {
        let bad = || CoreError::Invalid("That topic is not valid.".into());
        if raw.len() > MAX_TOPIC_CHARS {
            return Err(bad());
        }
        match raw {
            "environment" => Ok(Self::Environment),
            "shell" => Ok(Self::Shell),
            "shell-auxiliary" => Ok(Self::ShellAuxiliary),
            "engine-updates" => Ok(Self::EngineUpdates),
            "usage-scan" => Ok(Self::UsageScan),
            "engine-host" => Ok(Self::EngineHost),
            "account-approval" => Ok(Self::AccountApproval),
            "account-approvals" => Ok(Self::AccountApprovals),
            _ => match raw.split_once(':') {
                Some(("thread", id)) if !id.is_empty() && id.len() <= 128 => {
                    Ok(Self::Thread(id.to_owned()))
                }
                Some(("crew-channel", id)) if !id.is_empty() && id.len() <= 128 => {
                    Ok(Self::CrewChannel(id.to_owned()))
                }
                Some(("explorer", pairs)) if !pairs.is_empty() => {
                    Ok(Self::Explorer(pairs.to_owned()))
                }
                Some(("vcs-branch", pairs)) if !pairs.is_empty() => {
                    Ok(Self::VcsBranch(pairs.to_owned()))
                }
                Some(("vcs-status", pairs)) if !pairs.is_empty() => {
                    Ok(Self::VcsStatus(pairs.to_owned()))
                }
                Some(("setup", id)) if !id.is_empty() && id.len() <= 128 => {
                    Ok(Self::Setup(id.to_owned()))
                }
                _ => Err(bad()),
            },
        }
    }
}

/// `GET /api/stream`: the stream's id in a `hello` frame, then every subscribed topic's frames until the client leaves.
async fn open(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let (id, rx, lease) = state.access.streams.open(&principal(&state, &headers)?)?;
    let hello = Event::default()
        .event("hello")
        .json_data(json!({
            "stream_id": id,
            "version": VERSION,
            "epoch": state.core.store_epoch(),
        }))
        .expect("a hello serializes");
    let frames = stream::unfold((rx, lease, 0u64), |(mut rx, lease, count)| async move {
        let out = rx.recv().await?;
        let count = count + 1;
        let data = match out.body {
            Body::Event(event) => json!({ "topic": out.topic, "seq": out.seq, "event": event }),
            Body::Control(control, reason) => {
                let mut data = json!({ "topic": out.topic, "control": control });
                if let Some(reason) = reason {
                    data["reason"] = json!(reason);
                }
                data
            }
        };
        let frame = Event::default()
            .event("topic")
            .id(count.to_string())
            .json_data(data)
            .expect("a topic frame serializes");
        Some((Ok(frame), (rx, lease, count)))
    });
    let frames = stream::once(async move { Ok(hello) }).chain(frames);
    Ok(Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)))
}

/// A debug build started with `ORBYN_E2E_STREAM_CONNECTIONS=1` answers `GET /api/stream/connections`, so an end-to-end spec can
/// assert one connection per window. A release build never reads the variable: the function is `false`, and the route is 404.
#[cfg(debug_assertions)]
fn connections_hook() -> bool {
    std::env::var("ORBYN_E2E_STREAM_CONNECTIONS").as_deref() == Ok("1")
}

#[cfg(not(debug_assertions))]
fn connections_hook() -> bool {
    false
}

/// `GET /api/stream/connections`: how many streams are open, so a test can assert one per window. Test hook only (see above).
async fn connections(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    if !connections_hook() {
        return Err(CoreError::NotFound("route".into()).into());
    }
    Ok(Json(json!({ "open": state.access.streams.open_count() })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Subscribe {
    topic: String,
    #[serde(default)]
    last_seq: Option<i64>,
    #[serde(default)]
    epoch: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unsubscribe {
    topic: String,
}

/// `POST /api/stream/{id}/subscribe`: start a topic. A topic that is already subscribed restarts from `last_seq`.
async fn subscribe(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Subscribe>,
) -> ApiResult<StatusCode> {
    let principal = principal(&state, &headers)?;
    let hub = state.access.streams.clone();
    let tx = hub.sender(&id, &principal)?;
    let topic = Topic::parse(&body.topic)?;
    if state.remote && matches!(topic, Topic::AccountApproval | Topic::AccountApprovals) {
        return Err(ApiFailure::forbidden(
            "local_only",
            "Do this from the computer the app runs on.",
        ));
    }
    let task = start(
        state.core.clone(),
        hub.clone(),
        id.clone(),
        tx,
        body.topic.clone(),
        topic,
        body.last_seq.unwrap_or(0).max(0),
        body.epoch,
    )
    .await?;
    hub.attach(&id, &principal, &body.topic, task.abort_handle())?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/stream/{id}/unsubscribe`: end a topic.
async fn unsubscribe(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Unsubscribe>,
) -> ApiResult<StatusCode> {
    state
        .access
        .streams
        .detach(&id, &principal(&state, &headers)?, &body.topic)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Puts one frame in the stream's queue. A client that takes none for the hub's patience (30 s) has its whole stream closed, and so does a
/// stream whose response is gone; the caller stops either way.
async fn put(hub: &Hub, id: &str, tx: &mpsc::Sender<Out>, out: Out) -> bool {
    if tx.send_timeout(out, hub.patience()).await.is_ok() {
        return true;
    }
    hub.close(id);
    false
}

fn event(topic: &str, seq: Option<i64>, payload: &impl serde::Serialize) -> Option<Out> {
    Some(Out {
        topic: topic.to_owned(),
        seq,
        body: Body::Event(serde_json::to_value(payload).ok()?),
    })
}

fn control(topic: &str, word: &'static str, reason: Option<&'static str>) -> Out {
    Out {
        topic: topic.to_owned(),
        seq: None,
        body: Body::Control(word, reason),
    }
}

/// Checks what the topic's separate route checks, then feeds it from the same source. Refusals are answered by the subscribe; what
/// goes wrong later is a control frame.
#[allow(clippy::too_many_arguments)]
async fn start(
    core: Arc<Core>,
    hub: Arc<Hub>,
    id: String,
    tx: mpsc::Sender<Out>,
    key: String,
    topic: Topic,
    last: i64,
    epoch: Option<String>,
) -> Result<JoinHandle<()>, CoreError> {
    if epoch
        .as_deref()
        .is_some_and(|client_epoch| client_epoch != core.store_epoch())
    {
        return Ok(tokio::spawn(async move {
            put(
                &hub,
                &id,
                &tx,
                control(&key, "resync", Some("epoch_mismatch")),
            )
            .await;
        }));
    }
    Ok(match topic {
        Topic::Thread(thread) => {
            core.thread(&thread)?;
            let newest = core.thread_latest_seq(&thread)?;
            let mut log = follower(&core, &thread, last);
            tokio::spawn(async move {
                if last > newest {
                    // The log is behind where the client says it was: its copy is of another log. It re-reads from 0.
                    put(&hub, &id, &tx, control(&key, "resync", None)).await;
                    return;
                }
                while let Some(batch) = log.next_batch().await {
                    for item in batch {
                        let Some(out) = event(&key, Some(item.seq), &item) else {
                            continue;
                        };
                        if !put(&hub, &id, &tx, out).await {
                            return;
                        }
                    }
                }
                // The thread was deleted.
                put(&hub, &id, &tx, control(&key, "closed", Some("not_found"))).await;
            })
        }
        Topic::CrewChannel(thread_id) => {
            // Subscribe BEFORE snapshot to match `/api/crew/threads/{id}/channel/stream` race-freedom.
            let mut rx = core.crew_subscribe_thread_channel()?;
            let initial = core.crew_thread_channel_snapshot(&thread_id)?;
            tokio::spawn(async move {
                let mut seq: i64 = 1;
                if let Some(out) = event(
                    &key,
                    Some(seq),
                    &json!({ "kind": "snapshot", "event": initial }),
                ) && !put(&hub, &id, &tx, out).await
                {
                    return;
                }
                loop {
                    match rx.recv().await {
                        Ok(ev) if ev.thread_id == thread_id => {
                            seq += 1;
                            if let Some(out) =
                                event(&key, Some(seq), &json!({ "kind": "update", "event": ev }))
                                && !put(&hub, &id, &tx, out).await
                            {
                                return;
                            }
                        }
                        Ok(_) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            if let Ok(snap) = core.crew_thread_channel_snapshot(&thread_id) {
                                seq += 1;
                                if let Some(out) = event(
                                    &key,
                                    Some(seq),
                                    &json!({ "kind": "snapshot", "event": snap }),
                                ) && !put(&hub, &id, &tx, out).await
                                {
                                    return;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
                put(&hub, &id, &tx, control(&key, "closed", Some("gone"))).await;
            })
        }
        Topic::Environment => tokio::spawn(async move {
            let mut theme = Box::pin(environment_stream(core));
            while let Some(next) = theme.next().await {
                let Some(out) = event(&key, None, &next) else {
                    continue;
                };
                if !put(&hub, &id, &tx, out).await {
                    return;
                }
            }
        }),
        Topic::Shell | Topic::ShellAuxiliary => tokio::spawn(async move {
            let mut shell = Box::pin(shell_stream(&core, matches!(topic, Topic::ShellAuxiliary)));
            while let Some(next) = shell.next().await {
                let Some(out) = event(&key, None, &next) else {
                    continue;
                };
                if !put(&hub, &id, &tx, out).await {
                    return;
                }
            }
        }),
        Topic::EngineUpdates => tokio::spawn(async move {
            let mut updates = Box::pin(engine_update_stream(&core));
            while let Some(next) = updates.next().await {
                let Some(out) = event(&key, None, &next) else {
                    continue;
                };
                if !put(&hub, &id, &tx, out).await {
                    return;
                }
            }
            // The stream ended because this client fell behind a step it may have needed: it forgets what it showed.
            put(&hub, &id, &tx, control(&key, "resync", None)).await;
        }),
        Topic::UsageScan => tokio::spawn(async move {
            let mut progress = Box::pin(scan_progress_stream(&core));
            while let Some(next) = progress.next().await {
                let Some(out) = event(&key, None, &next) else {
                    continue;
                };
                if !put(&hub, &id, &tx, out).await {
                    return;
                }
            }
        }),
        Topic::EngineHost => {
            let core = Arc::clone(&core);
            tokio::spawn(async move {
                let fresh = core.engines.host_status_stream();
                let mut statuses = Box::pin(fresh.map(move |list| {
                    list.into_iter()
                        .map(|status| redacted(&core, status))
                        .collect::<Vec<_>>()
                }));
                while let Some(next) = statuses.next().await {
                    let Some(out) = event(&key, None, &next) else {
                        continue;
                    };
                    if !put(&hub, &id, &tx, out).await {
                        return;
                    }
                }
            })
        }
        Topic::AccountApproval => {
            let initial = core.account.poll_approval().await?;
            let frames = Box::pin(core.account.approval_stream(initial, APPROVAL_POLL));
            tokio::spawn(account::follow(hub, id, tx, key, frames))
        }
        Topic::AccountApprovals => {
            let initial = core.account.approval_requests().await?;
            let frames = Box::pin(
                core.account
                    .approval_requests_stream(initial, APPROVAL_REQUESTS_POLL),
            );
            tokio::spawn(account::follow(hub, id, tx, key, frames))
        }
        Topic::Explorer(pairs) => {
            let (ready, watches) = explorer_lease(&core, &pairs).await?;
            tokio::spawn(async move {
                for hint in ready {
                    let Some(out) = event(&key, None, &hint) else {
                        continue;
                    };
                    if !put(&hub, &id, &tx, out).await {
                        return;
                    }
                }
                futures_util::future::select_all(
                    watches.iter().map(|watch| Box::pin(watch.stopped())),
                )
                .await;
                put(&hub, &id, &tx, control(&key, "closed", Some("gone"))).await;
            })
        }
        Topic::Setup(thread) => {
            // A thread nobody has is the topic's refusal; the first frame is the setup as it stands, `null` when it has none.
            core.thread(&thread)?;
            let mut changes = core.setup_changes();
            tokio::spawn(async move {
                let mut last: Option<Value> = None;
                loop {
                    let Ok(now) = core.thread_setup(&thread) else {
                        // The thread was deleted.
                        put(&hub, &id, &tx, control(&key, "closed", Some("gone"))).await;
                        return;
                    };
                    let now = serde_json::to_value(now).unwrap_or(Value::Null);
                    if last.as_ref() != Some(&now) {
                        let Some(out) = event(&key, None, &now) else {
                            return;
                        };
                        if !put(&hub, &id, &tx, out).await {
                            return;
                        }
                        last = Some(now);
                    }
                    if changes.changed().await.is_err() {
                        return;
                    }
                }
            })
        }
        Topic::VcsBranch(pairs) => {
            // Validate pairs, acquire the explorer lease, and reject non-Git projects synchronously,
            // then run the initial Git reads inside the task so subscribe returns 204 immediately.
            let parsed = watch_pairs(&pairs)?;
            let (_, watches) = explorer_lease(&core, &pairs).await?;
            ensure_git_projects(&core, &parsed)?;
            spawn_worktree_follow(hub, id, tx, key, watches, async move {
                let follow = core.vcs_branch_follow(&parsed).await?;
                Ok(stream::unfold(follow, |mut follow| async move {
                    follow.next().await.map(|item| (item, follow))
                }))
            })
        }
        Topic::VcsStatus(pairs) => {
            // Validate pairs, acquire the explorer lease, and reject non-Git projects synchronously,
            // then run the initial Git reads inside the task so subscribe returns 204 immediately.
            let parsed = watch_pairs(&pairs)?;
            let (_, watches) = explorer_lease(&core, &pairs).await?;
            ensure_git_projects(&core, &parsed)?;
            spawn_worktree_follow(hub, id, tx, key, watches, async move {
                let follow = core.vcs_status_follow(&parsed).await?;
                Ok(stream::unfold(follow, |mut follow| async move {
                    follow.next().await.map(|item| (item, follow))
                }))
            })
        }
    })
}

fn ensure_git_projects(core: &Core, pairs: &[(String, String)]) -> Result<(), CoreError> {
    for (project_id, _) in pairs {
        let project = core.project(project_id)?;
        if !project.is_git {
            return Err(CoreError::Invalid(
                "That folder is not a Git repository.".into(),
            ));
        }
    }
    Ok(())
}

fn vcs_close_reason(error: &CoreError) -> &'static str {
    match error {
        CoreError::NotFound(_) => "not_found",
        CoreError::FolderUntrusted | CoreError::FolderUntrustedFiles => "forbidden",
        CoreError::Invalid(_) => "refused",
        CoreError::Gone(_) => "gone",
        _ => "unavailable",
    }
}

fn spawn_worktree_follow<T, S, F>(
    hub: Arc<Hub>,
    id: String,
    tx: mpsc::Sender<Out>,
    key: String,
    watches: Vec<Arc<orbyn_core::project::explorer::ExplorerWatch>>,
    init: F,
) -> JoinHandle<()>
where
    T: serde::Serialize + Send + 'static,
    S: Stream<Item = T> + Send + 'static,
    F: std::future::Future<Output = Result<S, CoreError>> + Send + 'static,
{
    tokio::spawn(async move {
        let ended = async {
            if watches.is_empty() {
                std::future::pending::<()>().await;
            } else {
                futures_util::future::select_all(
                    watches.iter().map(|watch| Box::pin(watch.stopped())),
                )
                .await;
            }
        };
        tokio::pin!(ended);
        let frames = tokio::select! {
            result = init => match result {
                Ok(frames) => frames,
                Err(error) => {
                    put(
                        &hub,
                        &id,
                        &tx,
                        control(&key, "closed", Some(vcs_close_reason(&error))),
                    )
                    .await;
                    return;
                }
            },
            () = &mut ended => {
                put(&hub, &id, &tx, control(&key, "closed", Some("gone"))).await;
                return;
            }
        };
        tokio::pin!(frames);
        loop {
            tokio::select! {
                next = frames.next() => {
                    let Some(next) = next else { break };
                    let Some(out) = event(&key, None, &next) else { continue };
                    if !put(&hub, &id, &tx, out).await {
                        return;
                    }
                }
                () = &mut ended => break,
            }
        }
        put(&hub, &id, &tx, control(&key, "closed", Some("gone"))).await;
    })
}

#[cfg(test)]
#[path = "stream_mux_tests.rs"]
mod tests;
