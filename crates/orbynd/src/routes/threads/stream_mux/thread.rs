//! Zero-copy thread event following and SSE topic frame encoding for `GET /api/stream`.

use std::sync::Arc;

use axum::response::sse::Event;
use orbyn_core::{Core, CoreError, RawThreadEvent};
use serde::Serialize;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::{control, put};
use crate::http::mux::{Body, Hub, Out};

const BATCH: u32 = 500;

async fn next_raw_batch(
    core: &Arc<Core>,
    thread_id: &str,
    cursor: &mut i64,
    wake: &mut watch::Receiver<i64>,
) -> Option<Vec<RawThreadEvent>> {
    loop {
        let (c, id, after) = (core.clone(), thread_id.to_owned(), *cursor);
        let res = tokio::task::spawn_blocking(move || c.thread_events_after_raw(&id, after, BATCH));
        let batch = match res.await {
            Ok(Ok(batch)) => batch,
            err => {
                tracing::warn!(?err, "could not read the raw event log");
                return None;
            }
        };
        if let Some(last) = batch.last() {
            *cursor = last.seq;
            return Some(batch);
        }
        // A closed channel means the thread was deleted.
        wake.changed().await.ok()?;
    }
}

pub(super) fn start(
    core: Arc<Core>,
    hub: Arc<Hub>,
    id: String,
    tx: mpsc::Sender<Out>,
    key: String,
    thread: String,
    mut cursor: i64,
) -> Result<JoinHandle<()>, CoreError> {
    core.thread(&thread)?;
    let newest = core.thread_latest_seq(&thread)?;
    let mut wake = core.subscribe_thread_events(&thread);
    Ok(tokio::spawn(async move {
        if cursor > newest {
            put(&hub, &id, &tx, control(&key, "resync", None)).await;
            return;
        }
        while let Some(batch) = next_raw_batch(&core, &thread, &mut cursor, &mut wake).await {
            for item in batch {
                let out = Out {
                    topic: key.clone(),
                    seq: Some(item.seq),
                    body: Body::RawThreadEvent(item),
                };
                if !put(&hub, &id, &tx, out).await {
                    return;
                }
            }
        }
        put(&hub, &id, &tx, control(&key, "closed", Some("not_found"))).await;
    }))
}

#[derive(Serialize)]
struct TopicFrame<'a, T> {
    topic: &'a str,
    seq: Option<i64>,
    event: &'a T,
}

#[derive(Serialize)]
struct ControlFrame<'a> {
    topic: &'a str,
    control: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

/// Serializes one multiplexed `topic` SSE frame directly without building an
/// intermediate `serde_json::Value` tree for raw stored thread events.
pub(super) fn encode_topic_frame(count: u64, out: &Out) -> Result<Event, axum::Error> {
    let base = Event::default().event("topic").id(count.to_string());
    let (topic, seq) = (out.topic.as_str(), out.seq);
    match &out.body {
        Body::RawThreadEvent(event) => base.json_data(TopicFrame { topic, seq, event }),
        Body::Event(event) => base.json_data(TopicFrame { topic, seq, event }),
        Body::Control(control, reason) => base.json_data(ControlFrame {
            topic,
            control,
            reason: *reason,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::{convert::Infallible, time::Duration};

    use axum::{body::to_bytes, response::IntoResponse, response::sse::Sse};
    use futures_util::stream;
    use orbyn_contracts::AgUiEvent;
    use orbyn_core::{Core, CoreConfig, crew::fixtures, store::Admission};
    use rusqlite::params;
    use serde_json::{Value, json};

    use super::*;
    use crate::{http::mux::Lease, routes::fixture::TempDir};

    fn setup(name: &str) -> (TempDir, Arc<Core>, String, Arc<Hub>) {
        let dir = TempDir::new(name);
        let cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        let core = Arc::new(Core::open(cfg).unwrap());
        let path = dir.path().to_string_lossy().into_owned();
        let proj = fixtures::project(&core, &path, "p", false);
        core.store.trust_project(&proj.id, "t").unwrap();
        let seed = fixtures::ThreadSeed::new(&proj.id, "t", "codex", &path);
        let th = fixtures::thread(&core, seed);
        let hub = Arc::new(Hub::with_patience(Duration::from_secs(2)));
        (dir, core, th.id, hub)
    }

    fn sub(core: &Arc<Core>, hub: &Arc<Hub>, tid: &str, last: i64) -> (mpsc::Receiver<Out>, Lease) {
        let (id, rx, lease) = hub.open("u").unwrap();
        let (tx, key) = (hub.sender(&id, "u").unwrap(), format!("thread:{tid}"));
        let (c, h, k) = (core.clone(), hub.clone(), key.clone());
        let task = start(c, h, id.clone(), tx, k, tid.into(), last).unwrap();
        hub.attach(&id, "u", &key, task.abort_handle()).unwrap();
        (rx, lease)
    }

    async fn render(count: u64, out: &Out) -> (String, Value) {
        let frame = encode_topic_frame(count, out).unwrap();
        let sse = Sse::new(stream::once(async move { Ok::<_, Infallible>(frame) }));
        let raw = to_bytes(sse.into_response().into_body(), usize::MAX)
            .await
            .unwrap();
        let wire = String::from_utf8(raw.to_vec()).unwrap();
        let data: String = wire
            .lines()
            .filter_map(|l| l.strip_prefix("data:").map(str::trim_start))
            .collect();
        (wire, serde_json::from_str(&data).unwrap())
    }

    async fn recv(rx: &mut mpsc::Receiver<Out>) -> Out {
        let wait = tokio::time::timeout(Duration::from_secs(2), rx.recv());
        wait.await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn raw_thread_sse_frames_match_typed_wire_format_and_resume_live() {
        let (_dir, core, tid, hub) = setup("stream-mux-raw-thread");
        let adm = Admission {
            thread_id: &tid,
            prompt: "hi",
            actor: "t",
        };
        let run = core.store.admit_run(adm).unwrap();
        let payload = json!([
            {"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": "Quote \"hi\" \\p\n日本語 🚀"},
            {"type": "TOOL_CALL_START", "toolCallId": "tc1", "toolCallName": "shell"},
            {"type": "CUSTOM", "name": "usage", "value": {"total": 99, "cached": null, "a": [1, true]}},
            {"type": "RUN_FINISHED", "threadId": tid, "runId": run.id, "outcome": {"type": "success"}}
        ]);
        let evs: Vec<AgUiEvent> = serde_json::from_value(payload).unwrap();
        core.store.append_run_events(&run.id, &evs).unwrap();
        let note = json!({"type": "CUSTOM", "name": "n", "value": {"k": null}});
        let note: AgUiEvent = serde_json::from_value(note).unwrap();
        core.store.append_thread_event(&tid, &note).unwrap();

        let typed = core.thread_events_after(&tid, 0, 100).unwrap();
        let topic = format!("thread:{tid}");
        let (mut rx, lease) = sub(&core, &hub, &tid, 0);
        for (idx, exp) in typed.iter().enumerate() {
            let out = recv(&mut rx).await;
            assert!(out.topic == topic && out.seq == Some(exp.seq));
            assert!(matches!(out.body, Body::RawThreadEvent(_)));
            let n = (idx + 1) as u64;
            let (wire, actual) = render(n, &out).await;
            assert!(wire.contains("event: topic\n") && wire.contains(&format!("id: {n}\n")));
            let legacy = super::super::event(&topic, Some(exp.seq), exp).unwrap();
            assert_eq!(actual, render(n, &legacy).await.1);
        }

        let end = serde_json::from_value(json!({"type": "TEXT_MESSAGE_END", "messageId": "m1"}));
        let live = core.store.append_thread_event(&tid, &end.unwrap()).unwrap();
        let live_out = recv(&mut rx).await;
        let legacy = super::super::event(&topic, Some(live.seq), &live).unwrap();
        assert_eq!(render(99, &live_out).await.1, render(99, &legacy).await.1);
        drop(lease);

        let (mut rx2, _lease2) = sub(&core, &hub, &tid, live.seq + 5);
        let resync = recv(&mut rx2).await;
        assert!(matches!(resync.body, Body::Control("resync", None)));
        let want = json!({"topic": topic, "control": "resync"});
        assert_eq!(render(1, &resync).await.1, want);
    }

    #[tokio::test]
    async fn malformed_stored_json_emits_valid_closed_control_without_panicking() {
        let (dir, core, tid, hub) = setup("stream-mux-raw-malformed");
        let bad = String::from_utf8(vec![b'{', b'"', b'b', b'a', b'd']).unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
        let ins = "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
                   VALUES (?1, 1, NULL, '2026-12-25T10:00:00Z', ?2)";
        conn.execute(ins, params![tid, bad]).unwrap();
        let upd = "UPDATE threads SET next_seq = 2 WHERE id = ?1";
        conn.execute(upd, [&tid]).unwrap();
        drop(conn);

        let topic = format!("thread:{tid}");
        let (mut rx, _lease) = sub(&core, &hub, &tid, 0);
        let frame = recv(&mut rx).await;
        let closed = matches!(frame.body, Body::Control("closed", Some("not_found")));
        assert!(closed);
        let exp = json!({"topic": topic, "control": "closed", "reason": "not_found"});
        assert_eq!(render(1, &frame).await.1, exp);
    }
}
