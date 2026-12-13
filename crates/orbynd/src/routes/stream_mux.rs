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
use orbyn_core::{Core, CoreError};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::explorer::{explorer_lease, watch_pairs};
use super::stream::{engine_update_stream, environment_stream, follower, shell_stream};
use crate::http::mux::{Body, Hub, Out};
use crate::http::{ApiJson, ApiResult, AppState};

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
            "epoch": state.core.store.epoch(),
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
        .is_some_and(|client_epoch| client_epoch != core.store.epoch())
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
            core.store.thread(&thread)?;
            let newest = core.store.latest_seq(&thread)?;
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
            core.store.thread(&thread)?;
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
        let project = core.store.project(project_id)?;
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
mod tests {
    use super::*;
    use crate::http::mux::QUEUE;

    #[tokio::test]
    async fn shell_topics_both_forward_ordinary_events() {
        let folder = crate::routes::fixture::TempDir::new("orbynd-mux-shell-roles");
        let core = Arc::new(
            Core::open(orbyn_core::CoreConfig::new(
                folder.path().join("data"),
                "http://127.0.0.1:1".into(),
            ))
            .unwrap(),
        );
        let hub = Arc::new(Hub::default());
        let (id, mut rx, _lease) = hub.open("test").unwrap();
        let tx = hub.sender(&id, "test").unwrap();
        let aux = start(
            core.clone(),
            hub.clone(),
            id.clone(),
            tx.clone(),
            "shell-auxiliary".into(),
            Topic::ShellAuxiliary,
            0,
            None,
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while core.shell.status().windows < 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        core.shell
            .publish_for_test(orbyn_contracts::ShellEvent::ShowPreview {
                thread_id: "t".into(),
                tab_id: "p".into(),
            });
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.topic, "shell-auxiliary");
        assert!(matches!(first.body, Body::Event(ref value) if value["type"] == "show_preview"));
        let main = start(
            core.clone(),
            hub.clone(),
            id.clone(),
            tx,
            "shell".into(),
            Topic::Shell,
            0,
            None,
        )
        .await
        .unwrap();
        let held = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(held.topic, "shell");
        assert!(matches!(held.body, Body::Event(ref value) if value["type"] == "show_preview"));
        assert!(
            tokio::time::timeout(Duration::from_millis(25), rx.recv())
                .await
                .is_err()
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            while core.shell.status().windows < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            core.shell
                .on_line(r#"{"type":"menu_command","command":"usage.open"}"#)
        );
        let mut names = Vec::new();
        for _ in 0..2 {
            names.push(
                tokio::time::timeout(Duration::from_secs(5), rx.recv())
                    .await
                    .unwrap()
                    .unwrap()
                    .topic,
            );
        }
        names.sort();
        assert_eq!(names, ["shell", "shell-auxiliary"]);
        aux.abort();
        main.abort();
    }

    /// Stands for a shell watch or an explorer lease: dropped when the task holding it ends.
    struct Held(#[allow(dead_code)] tokio::sync::oneshot::Sender<()>);

    #[tokio::test]
    async fn a_stream_that_takes_no_frame_is_closed_and_its_topic_tasks_release_what_they_hold() {
        let hub = Arc::new(Hub::with_patience(Duration::from_millis(50)));
        let (id, rx, _lease) = hub.open("alice").unwrap();
        let tx = hub.sender(&id, "alice").unwrap();
        let (held_tx, released) = tokio::sync::oneshot::channel::<()>();
        let held = Held(held_tx);
        let task = tokio::spawn(async move {
            let _held = held;
            std::future::pending::<()>().await;
        });
        hub.attach(&id, "alice", "shell", task.abort_handle())
            .unwrap();
        // The client reads nothing: the queue fills to 1,024 frames, and the next one waits out the patience.
        for n in 0..QUEUE {
            assert!(
                put(&hub, &id, &tx, control("shell", "resync", None)).await,
                "frame {n} fits"
            );
        }
        assert_eq!(hub.open_count(), 1);
        assert!(
            !put(&hub, &id, &tx, control("shell", "resync", None)).await,
            "the 1,025th frame closes the stream"
        );
        assert_eq!(hub.open_count(), 0, "the stream is gone");
        assert!(
            released.await.is_err(),
            "the shell watch and explorer lease the tasks held are released"
        );
        assert!(matches!(hub.sender(&id, "alice"), Err(CoreError::Gone(_))));
        drop(rx);
    }

    #[tokio::test]
    async fn worktree_follow_returns_immediately_and_streams_frames_once_async_setup_completes() {
        let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
        let (id, mut rx, _lease) = hub.open("alice").unwrap();
        let tx = hub.sender(&id, "alice").unwrap();
        let (release, ready) = tokio::sync::oneshot::channel::<()>();
        let topic = "vcs-status:[[\"p1\",\"wt-1\"]]".to_owned();
        let handle = spawn_worktree_follow(
            hub.clone(),
            id.clone(),
            tx,
            topic.clone(),
            Vec::new(),
            async move {
                let _ = ready.await;
                Ok(stream::iter(vec![
                    json!({ "branch": "main", "changed": 0 }),
                ]))
            },
        );
        // The subscribe path returned a JoinHandle without awaiting `ready`.
        assert!(rx.try_recv().is_err());
        release.send(()).unwrap();
        let first = rx.recv().await.expect("initial snapshot frame");
        assert_eq!(first.topic, topic);
        match first.body {
            Body::Event(payload) => assert_eq!(payload["branch"], "main"),
            Body::Control(word, reason) => panic!("expected event, got control {word} {reason:?}"),
        }
        let closed = rx.recv().await.expect("closed frame when stream ends");
        assert!(matches!(closed.body, Body::Control("closed", Some("gone"))));
        let _ = handle.await;
    }

    #[tokio::test]
    async fn worktree_follow_emits_closed_control_when_async_setup_fails() {
        let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
        let (id, mut rx, _lease) = hub.open("alice").unwrap();
        let tx = hub.sender(&id, "alice").unwrap();
        let topic = "vcs-branch:[[\"p1\",\"wt-1\"]]".to_owned();
        let handle = spawn_worktree_follow::<Value, stream::Empty<Value>, _>(
            hub.clone(),
            id.clone(),
            tx,
            topic.clone(),
            Vec::new(),
            async { Err(CoreError::NotFound("worktree".into())) },
        );
        let frame = rx.recv().await.expect("closed control frame");
        assert_eq!(frame.topic, topic);
        assert!(matches!(
            frame.body,
            Body::Control("closed", Some("not_found"))
        ));
        let _ = handle.await;
    }

    #[test]
    fn parses_crew_channel_topics_and_rejects_empty_ids() {
        assert!(matches!(
            Topic::parse("crew-channel:thread-123"),
            Ok(Topic::CrewChannel(ref id)) if id == "thread-123"
        ));
        assert!(Topic::parse("crew-channel:").is_err());
    }

    #[tokio::test]
    async fn crew_channel_topic_delivers_a_snapshot_then_an_update_and_refuses_a_blank_id() {
        use orbyn_contracts::{CrewThreadMode, ThreadPostRequest};
        use orbyn_core::{Core, CoreConfig};

        let folder = crate::routes::fixture::TempDir::new("stream-mux-crew");
        let dir = folder.path().to_owned();
        let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        let project =
            orbyn_core::crew::fixtures::project(&core, &dir.to_string_lossy(), "p", false);

        let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
        let (id, mut rx, _lease) = hub.open("alice").unwrap();
        let tx = hub.sender(&id, "alice").unwrap();
        start(
            core.clone(),
            hub.clone(),
            id.clone(),
            tx,
            "crew-channel:th-mux".into(),
            Topic::CrewChannel("th-mux".into()),
            0,
            None,
        )
        .await
        .unwrap();

        let first = rx.recv().await.unwrap();
        assert_eq!(first.topic, "crew-channel:th-mux");
        assert_eq!(first.seq, Some(1));
        match first.body {
            Body::Event(value) => {
                assert_eq!(value["kind"], "snapshot");
                assert_eq!(value["event"]["thread_id"], "th-mux");
                assert_eq!(value["event"]["state"], "idle");
            }
            _ => panic!("expected a snapshot event"),
        }

        // A Solo post reaches the same broadcast the separate channel route reads.
        core.crew_post_thread_channel(
            "th-mux",
            &ThreadPostRequest {
                project_id: project.id,
                text: "hello".into(),
                mode: Some(CrewThreadMode::Solo),
                reply_to_task_id: None,
                run_solo_once: false,
                estimated_files: None,
                requires_new_test: false,
                target_bot_id: None,
            },
        )
        .await
        .unwrap();
        let update = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(update.seq, Some(2));
        match update.body {
            Body::Event(value) => {
                assert_eq!(value["kind"], "update");
                assert_eq!(value["event"]["state"], "cos_direct");
            }
            _ => panic!("expected an update event"),
        }

        // The subscribe answers the topic's own refusal for an id it cannot use.
        let (id, _rx, _lease) = hub.open("bob").unwrap();
        let tx = hub.sender(&id, "bob").unwrap();
        let refused = start(
            core,
            hub.clone(),
            id,
            tx,
            "crew-channel:   ".into(),
            Topic::CrewChannel("   ".into()),
            0,
            None,
        )
        .await
        .unwrap_err();
        assert!(matches!(refused, CoreError::Invalid(_)), "{refused:?}");
    }

    #[tokio::test]
    async fn epoch_mismatch_emits_resync_control_frame() {
        use orbyn_core::{Core, CoreConfig};

        let folder = crate::routes::fixture::TempDir::new("stream-mux-epoch");
        let dir = folder.path().to_owned();
        let config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
        let core = Arc::new(Core::open(config).unwrap());

        let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
        let (id, mut rx, _lease) = hub.open("alice").unwrap();
        let tx = hub.sender(&id, "alice").unwrap();
        start(
            core,
            hub,
            id,
            tx,
            "thread:any-thread".into(),
            Topic::Thread("any-thread".into()),
            0,
            Some("stale-epoch".into()),
        )
        .await
        .unwrap();

        let frame = rx.recv().await.expect("resync control frame");
        assert_eq!(frame.topic, "thread:any-thread");
        assert!(
            matches!(frame.body, Body::Control("resync", Some("epoch_mismatch"))),
            "expected epoch_mismatch resync"
        );
    }
}
