//! Edge-case regression tests for live daemon reconnects, `ActiveRunTracker`, `StreamControl`, worktree fallback, `/api/info` refresh, and SSE delivery.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_native_app::shell::daemon::{
    LiveDaemonEvent as Ev, LiveDaemonHandle, ShellAction as Act,
    spawn_live_daemon_worker_with_client,
};
use orbyn_native_client::OrbyndClient;
use orbyn_native_client::auth::AuthCredentials;
use orbyn_native_client::sse::{StreamControlKind as Ck, StreamEvent as Se};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

type EvRx = mpsc::UnboundedReceiver<Ev>;
type SseTx = mpsc::UnboundedSender<String>;
type SseSlot = Result<mpsc::UnboundedReceiver<String>, (u16, &'static str)>;

#[derive(Debug, Clone)]
struct Req(String, String, String);

#[derive(Default)]
struct MockSrv {
    reqs: Mutex<Vec<Req>>,
    slots: Mutex<VecDeque<SseSlot>>,
    ver: Mutex<String>,
    ws_delay_ms: AtomicUsize,
    flags: [AtomicBool; 3],
    sse_out: Mutex<Option<SseTx>>,
}

impl MockSrv {
    fn push_sse(&self) -> SseTx {
        let (tx, rx) = mpsc::unbounded_channel();
        self.slots.lock().expect("lock").push_back(Ok(rx));
        tx
    }
    fn reqs(&self) -> Vec<Req> {
        self.reqs.lock().expect("lock").clone()
    }
}

fn j(s: &str) -> Option<Value> {
    Some(serde_json::from_str(s).expect("json"))
}
fn run_json(id: &str, tid: &str) -> Option<Value> {
    Some(
        json!({"id": id, "thread_id": tid, "state": "running", "error": null, "started_at": "2026-01-01T00:00:00Z", "ended_at": null}),
    )
}

async fn read_req(s: &mut TcpStream) -> Option<Req> {
    let (mut buf, mut tmp) = (Vec::with_capacity(2048), [0u8; 1024]);
    let end = loop {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut p = lines.next()?.split_whitespace();
    let (m, tgt) = (p.next()?.into(), p.next()?.into());
    let clen = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0);
    while buf.len() < end + clen {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    Some(Req(
        m,
        tgt,
        String::from_utf8_lossy(&buf[end..end + clen]).into(),
    ))
}

async fn handle_req(srv: &MockSrv, req: &Req) -> (u16, Option<Value>) {
    let path = req.1.split('?').next().unwrap_or(&req.1);
    match (req.0.as_str(), path) {
        ("GET", "/api/info") => {
            let v = srv.ver.lock().expect("lock").clone();
            (
                200,
                Some(
                    json!({"version": v, "remote": false, "platform": "macos", "environment_label": "Edge", "crew_preview": false, "stream": 1}),
                ),
            )
        }
        ("GET", "/api/workspace") => {
            let d = srv.ws_delay_ms.load(Ordering::Relaxed);
            if d > 0 {
                tokio::time::sleep(Duration::from_millis(d as u64)).await;
            }
            (
                200,
                j(
                    r#"{"configured":true,"default_url":"https://example.test/s.git","library":null,"targets":[]}"#,
                ),
            )
        }
        ("GET", "/api/projects/proj_1/worktrees") => (
            200,
            j(
                r#"{"project_id":"proj_1","git":true,"worktrees":[{"id":"wt_first","path":"/tmp/wt","name":"wt","branch":"main","detached":false,"head":"a","is_main":true,"is_subfolder":false,"read_only":false,"read_only_reason":null,"threads":[],"dirty":null}]}"#,
            ),
        ),
        ("GET", "/api/projects/proj_1/worktrees/wt_first/file") => (
            200,
            j(
                r#"{"worktree_id":"wt_first","path":"src/lib.rs","kind":"text","content":"pub fn ok() {}","size":14,"revision":"r1","change":null,"read_only":false}"#,
            ),
        ),
        ("POST", "/api/stream/s4/subscribe") if req.2.contains("\"thread:t1\"") => {
            srv.flags[0].store(true, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(550)).await;
            (410, j(r#"{"error":"gone"}"#))
        }
        ("POST", t) if t.ends_with("/subscribe") && req.2.contains("\"crew-channel:") => {
            (404, j(r#"{"error":"none"}"#))
        }
        ("POST", t) if t.ends_with("/subscribe") => (204, None),
        ("POST", "/api/threads/t1/force-stop") => {
            (200, j(r#"{"run_id":"r_forced","state":"cancelled"}"#))
        }
        ("POST", "/api/threads/t1/runs") => (200, run_json("r_stale", "t1")),
        ("POST", "/api/runs/r_stale/cancel") => (409, j(r#"{"error":"RunClosed"}"#)),
        ("POST", "/api/threads/t2/runs") => {
            srv.flags[1].store(true, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(80)).await;
            (200, run_json("r_late", "t2"))
        }
        ("POST", "/api/runs/r_late/cancel") => (204, None),
        ("POST", "/api/threads/t3/runs") => {
            srv.flags[2].store(true, Ordering::Relaxed);
            if let Some(tx) = srv.sse_out.lock().expect("lock").take() {
                let ev = json!({"type": "RUN_FINISHED", "threadId": "t3", "runId": "r_fast"});
                let _ = tx.send(thread_sse("t3", 9, "r_fast", ev));
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
            (200, run_json("r_fast", "t3"))
        }
        ("POST", t) if t.ends_with("/force-stop") => (200, j(r#"{"run_id":null,"state":null}"#)),
        _ => (404, j(r#"{"error":"not found"}"#)),
    }
}

fn spawn_srv(rt: &Runtime, srv: Arc<MockSrv>) -> String {
    let l = rt.block_on(TcpListener::bind("127.0.0.1:0")).expect("bind");
    let addr = l.local_addr().expect("addr");
    rt.spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let srv = Arc::clone(&srv);
            tokio::spawn(async move {
                let Some(req) = read_req(&mut s).await else { return; };
                if req.0 == "GET" && req.1.starts_with("/api/stream") {
                    let slot = srv.slots.lock().expect("lock").pop_front();
                    match slot {
                        Some(Ok(mut rx)) => {
                            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n").await;
                            while let Some(c) = rx.recv().await { if s.write_all(c.as_bytes()).await.is_err() { break; } }
                        }
                        Some(Err((c, t))) => {
                            let m = format!("HTTP/1.1 {c} Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{t}", t.len());
                            let _ = s.write_all(m.as_bytes()).await;
                        }
                        None => {}
                    }
                    return;
                }
                srv.reqs.lock().expect("lock").push(req.clone());
                let (st, val) = handle_req(&srv, &req).await;
                let b = val.map(|v| serde_json::to_string(&v).expect("json")).unwrap_or_default();
                let msg = format!("HTTP/1.1 {st} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
                let _ = s.write_all(msg.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

fn hello(id: &str, ep: &str) -> String {
    format!(
        "event: hello\nid: 1\ndata: {{\"stream_id\":\"{id}\",\"version\":1,\"epoch\":\"{ep}\"}}\n\n"
    )
}
fn thread_sse(tid: &str, seq: i64, rid: &str, ev: Value) -> String {
    let f = json!({"topic": format!("thread:{tid}"), "seq": seq, "event": {"seq": seq, "thread_id": tid, "run_id": rid, "ts": "2026-01-01T00:00:01Z", "event": ev}});
    format!("event: topic\nid: {seq}\ndata: {f}\n\n")
}
fn delta_sse(tid: &str, seq: i64, d: &str) -> String {
    let ev = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": d});
    thread_sse(tid, seq, "r_1", ev)
}

struct C {
    rt: Arc<Runtime>,
    srv: Arc<MockSrv>,
    h: LiveDaemonHandle,
    rx: EvRx,
}
impl C {
    fn new(sse_count: usize) -> (Self, Vec<SseTx>) {
        let rt = Arc::new(Runtime::new().expect("rt"));
        let srv = Arc::new(MockSrv::default());
        *srv.ver.lock().expect("lock") = "1.0.0".into();
        let txs: Vec<_> = (0..sse_count).map(|_| srv.push_sse()).collect();
        txs[0].send(hello("s1", "ep-1")).expect("hello");
        let ep = spawn_srv(&rt, Arc::clone(&srv));
        let client =
            OrbyndClient::new(&ep, AuthCredentials::new("tok-edge", None)).expect("client");
        let (tx, rx) = mpsc::unbounded_channel();
        let h = spawn_live_daemon_worker_with_client(&rt, client, ep, tx);
        let mut c = Self { rt, srv, h, rx };
        c.wait_ev(|e| matches!(e, Ev::StreamEvent { event } if matches!(&**event, Se::Hello(_))));
        (c, txs)
    }
    fn recv_until<T>(&mut self, mut p: impl FnMut(&Ev) -> Option<T>) -> T {
        let rx = &mut self.rx;
        self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = rx.recv().await {
                    if let Some(v) = p(&ev) {
                        return v;
                    }
                }
                panic!("closed");
            })
            .await
            .expect("timeout")
        })
    }
    fn wait_ev(&mut self, mut p: impl FnMut(&Ev) -> bool) {
        self.recv_until(|e| p(e).then_some(()));
    }
    fn sleep(&self, ms: u64) {
        self.rt.block_on(async {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        });
    }
    fn poll<T>(&self, mut f: impl FnMut() -> Option<T>) -> T {
        self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Some(v) = f() {
                        return v;
                    }
                    tokio::time::sleep(Duration::from_millis(8)).await;
                }
            })
            .await
            .expect("timeout poll")
        })
    }
    fn wait_flag(&self, i: usize) {
        self.poll(|| self.srv.flags[i].load(Ordering::Relaxed).then_some(()));
    }
    fn req_count(&self, tgt: &str) -> usize {
        self.srv.reqs().into_iter().filter(|r| r.1 == tgt).count()
    }
    fn has_sub(&self, sid: &str, topic: &str) -> bool {
        let (tgt, ndl) = (
            format!("/api/stream/{sid}/subscribe"),
            format!("\"{topic}\""),
        );
        self.srv
            .reqs()
            .iter()
            .any(|r| r.1 == tgt && r.2.contains(&ndl))
    }
    fn wait_sub(&self, sid: &str, topic: &str) -> Value {
        let (tgt, ndl) = (
            format!("/api/stream/{sid}/subscribe"),
            format!("\"{topic}\""),
        );
        let b = self.poll(|| {
            self.srv
                .reqs()
                .into_iter()
                .find(|r| r.1 == tgt && r.2.contains(&ndl))
                .map(|r| r.2)
        });
        serde_json::from_str(&b).expect("json")
    }
    fn send(&self, a: Act) {
        self.h.send(a).expect("act");
    }
    fn sub(&self, t: &str) {
        self.send(Act::SubscribeThread {
            thread_id: t.into(),
        });
    }
    fn cancel(&self, t: &str) {
        self.send(Act::CancelTurn {
            thread_id: t.into(),
            run_id: None,
        });
    }
    fn turn(&self, t: &str) {
        self.send(Act::SendTurn {
            thread_id: t.into(),
            text: "go".into(),
            provider_id: None,
            model_id: None,
            effort: None,
            attachment_ids: vec![],
        });
    }
}

#[test]
fn reconnect_hello_resubscribes_with_last_seq_resets_on_epoch_and_suppresses_stale_410() {
    let (mut c, txs) = C::new(5);
    let [s1, s2, s3, s4, s5]: [SseTx; 5] = txs.try_into().expect("5");
    c.sub("t1");
    c.wait_sub("s1", "thread:t1");
    s1.send(delta_sse("t1", 42, "hi")).expect("delta");
    c.wait_ev(|e| matches!(e, Ev::StreamDelta { delta, .. } if delta == "hi"));
    drop(s1);

    s2.send(hello("s2", "ep-1")).expect("s2");
    let b2 = c.wait_sub("s2", "thread:t1");
    assert!(b2["last_seq"] == 42 && b2["epoch"] == "ep-1");
    drop(s2);

    s3.send(hello("s3", "ep-2")).expect("s3");
    let b3 = c.wait_sub("s3", "thread:t1");
    assert!(b3["last_seq"].is_null() && b3["epoch"] == json!("ep-2"));
    drop(s3);

    s4.send(hello("s4", "ep-2")).expect("s4");
    c.wait_flag(0);
    drop(s4);
    s5.send(hello("s5", "ep-2")).expect("s5");
    c.wait_sub("s5", "thread:t1");
    c.sleep(350);
    while let Ok(ev) = c.rx.try_recv() {
        assert!(
            !matches!(ev, Ev::ActionFailed { .. }),
            "stale error: {ev:?}"
        );
    }
    drop(s5);
}

#[test]
fn control_resync_closed_and_fatal_401_disconnects() {
    let (mut c, txs) = C::new(2);
    c.srv
        .slots
        .lock()
        .expect("lock")
        .push_back(Err((401, "unauthorized")));
    let [s1, s2]: [SseTx; 2] = txs.try_into().expect("2");
    c.sub("t1");
    c.sub("t2");
    c.wait_sub("s1", "thread:t1");
    c.wait_sub("s1", "thread:t2");

    s1.send(delta_sse("t1", 10, "a")).expect("seq10");
    c.wait_ev(|e| matches!(e, Ev::StreamDelta { .. }));
    s1.send("event: topic\ndata: {\"topic\":\"thread:t1\",\"control\":\"resync\",\"reason\":\"lagged\"}\n\n".into()).expect("resync");
    let resync = c.poll(|| {
        let mut ms: Vec<_> = c
            .srv
            .reqs()
            .into_iter()
            .filter(|r| r.1 == "/api/stream/s1/subscribe" && r.2.contains("\"thread:t1\""))
            .collect();
        (ms.len() >= 2).then(|| ms.pop()).flatten()
    });
    assert!(serde_json::from_str::<Value>(&resync.2).expect("json")["last_seq"].is_null());

    s1.send("event: topic\ndata: {\"topic\":\"thread:t2\",\"control\":\"closed\",\"reason\":\"deleted\"}\n\n".into()).expect("closed");
    c.wait_ev(|e| matches!(e, Ev::StreamEvent { event } if matches!(&**event, Se::Control(ctrl) if matches!(ctrl.kind, Ck::Closed))));
    drop(s1);

    s2.send(hello("s2", "ep-1")).expect("s2");
    c.wait_sub("s2", "thread:t1");
    c.sleep(60);
    assert!(!c.has_sub("s2", "thread:t2"));
    drop(s2);

    let reason = c.recv_until(|e| match e {
        Ev::Disconnected { reason } => Some(reason.clone()),
        _ => None,
    });
    assert!(
        reason.contains("401") || reason.to_lowercase().contains("fatal"),
        "unexpected: {reason}"
    );
}

#[test]
fn cancel_turn_force_stop_409_unwedge_inflight_cancel_and_out_of_order_finish() {
    let (mut c, txs) = C::new(1);
    let [sse]: [SseTx; 1] = txs.try_into().expect("1");
    *c.srv.sse_out.lock().expect("lock") = Some(sse.clone());

    c.cancel("t1");
    c.wait_ev(|e| matches!(e, Ev::TurnCancelled { thread_id, run_id } if thread_id == "t1" && run_id.as_deref() == Some("r_forced")));

    c.turn("t1");
    c.wait_ev(|e| matches!(e, Ev::TurnStarted { thread_id, .. } if thread_id == "t1"));
    c.cancel("t1");
    c.wait_ev(|e| matches!(e, Ev::ActionFailed { action, .. } if action == "CancelTurn"));
    c.cancel("t1");
    c.wait_ev(|e| matches!(e, Ev::TurnCancelled { thread_id, .. } if thread_id == "t1"));
    assert_eq!(c.req_count("/api/runs/r_stale/cancel"), 1);

    c.turn("t2");
    c.wait_flag(1);
    c.cancel("t2");
    c.wait_ev(|e| matches!(e, Ev::TurnCancelled { thread_id, run_id: Some(id) } if thread_id == "t2" && id == "r_late"));
    while let Ok(ev) = c.rx.try_recv() {
        assert!(
            !matches!(ev, Ev::TurnStarted { ref thread_id, .. } if thread_id == "t2"),
            "late TurnStarted: {ev:?}"
        );
    }

    c.turn("t3");
    c.wait_flag(2);
    c.wait_ev(|e| matches!(e, Ev::TurnStarted { thread_id, .. } if thread_id == "t3"));
    c.cancel("t3");
    c.wait_ev(|e| matches!(e, Ev::TurnCancelled { thread_id, .. } if thread_id == "t3"));
    assert_eq!(c.req_count("/api/threads/t3/force-stop"), 1);
    assert_eq!(c.req_count("/api/runs/r_fast/cancel"), 0);
    drop(sse);
}

#[test]
fn read_file_worktree_fallback_refresh_info_and_concurrent_sse_during_slow_refresh() {
    let (mut c, txs) = C::new(1);
    let [sse]: [SseTx; 1] = txs.try_into().expect("1");

    c.h.send(Act::ReadFile {
        thread_id: None,
        project_id: Some("proj_1".into()),
        worktree_id: None,
        path: "src/lib.rs".into(),
    })
    .expect("read");
    let ef = c.recv_until(|e| {
        if let Ev::FileLoaded {
            path,
            explorer_file: Some(ef),
            ..
        } = e
            && path == "src/lib.rs"
        {
            Some(ef.clone())
        } else {
            None
        }
    });
    assert_eq!(ef.worktree_id, "wt_first");
    assert_eq!(ef.content, "pub fn ok() {}");

    *c.srv.ver.lock().expect("lock") = "2.0.0-refreshed".into();
    c.srv.ws_delay_ms.store(150, Ordering::Relaxed);
    c.sub("t9");
    c.wait_sub("s1", "thread:t9");

    c.h.send(Act::Refresh).expect("refresh");
    c.sleep(20);
    sse.send(delta_sse("t9", 1, "fast-sse")).expect("delta");
    let mut order = Vec::new();
    let snap = c.recv_until(|e| match e {
        Ev::StreamDelta { delta, .. } if delta == "fast-sse" => {
            order.push("delta");
            None
        }
        Ev::Hydrated { snapshot } => {
            order.push("hydrated");
            Some(snapshot.clone())
        }
        _ => None,
    });
    assert_eq!(order, vec!["delta", "hydrated"]);
    assert_eq!(snap.info.expect("info").version, "2.0.0-refreshed");
    drop(sse);
}
