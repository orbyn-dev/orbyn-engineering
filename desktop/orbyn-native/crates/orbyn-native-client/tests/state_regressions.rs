use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use orbyn_contracts::{AgUiEvent, PermissionMode, Run, RunState, Thread, ThreadEvent};
use orbyn_native_client::sse::{
    BackoffConfig, ResilientEvent, ResilientSseConfig, ResilientSseStream, StreamControl,
    StreamControlKind, StreamEvent, StreamStatus, StreamTopic,
};
use orbyn_native_client::state::{
    ComposerState, FileRefKind, ThreadCanvasState, parse_file_references, resolve_file_target,
};
use orbyn_native_client::{AuthCredentials, OrbyndClient};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn mk_thread(id: &str, cwd: &str) -> Thread {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "project_id": "p1",
        "title": id,
        "engine": "claude",
        "model": "sonnet",
        "cwd": cwd,
        "worktree": null,
        "skill_profile": null,
        "active_run": null,
        "last_run_state": null,
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-01T00:00:00Z"
    }))
    .expect("thread")
}

#[test]
fn canvas_seq_dedup_resync_isolation_and_thread_switch_reset() {
    let thr_1 = mk_thread("thr_1", "/ws/one");
    let thr_2 = mk_thread("thr_2", "");
    let mut canvas = ThreadCanvasState::new(Some("/stale".into()));
    canvas.load_thread(&thr_1, vec![], vec![], vec![], None, None);
    assert_eq!(canvas.workspace_root.as_deref(), Some("/ws/one"));
    assert_eq!(canvas.last_seq, None);
    assert!(!canvas.needs_rehydrate);

    let delta_ev = |tid: &str, seq: i64, delta: &str| StreamEvent::Thread {
        topic: format!("thread:{tid}"),
        seq: Some(seq),
        event: ThreadEvent {
            seq,
            thread_id: tid.into(),
            run_id: Some("r1".into()),
            ts: "2026-01-01T00:00:01Z".into(),
            event: AgUiEvent::TextMessageContent {
                message_id: "m1".into(),
                delta: delta.into(),
            },
        },
    };

    canvas.apply_stream_event(&delta_ev("thr_1", 4, "hello"));
    // Duplicate or older seq must be ignored; different thread must be ignored.
    canvas.apply_stream_event(&delta_ev("thr_1", 4, " DUP"));
    canvas.apply_stream_event(&delta_ev("thr_1", 3, " OLD"));
    canvas.apply_stream_event(&delta_ev("thr_other", 5, " OTHER"));
    canvas.apply_stream_event(&delta_ev("thr_1", 5, " world"));
    assert_eq!(canvas.messages.len(), 1);
    assert_eq!(canvas.messages[0].text, "hello world");
    assert_eq!(canvas.last_seq, Some(5));

    // Unrelated-topic Resync must NOT clear last_seq or set needs_rehydrate.
    canvas.apply_stream_event(&StreamEvent::Control(StreamControl {
        topic: StreamTopic::Thread("thr_other".into()),
        kind: StreamControlKind::Resync,
        reason: Some("lag".into()),
    }));
    canvas.apply_stream_event(&StreamEvent::Control(StreamControl {
        topic: StreamTopic::Environment,
        kind: StreamControlKind::Resync,
        reason: Some("lag".into()),
    }));
    assert_eq!(canvas.last_seq, Some(5));
    assert!(!canvas.needs_rehydrate);

    // Matching-topic Resync resets last_seq and marks needs_rehydrate.
    canvas.apply_stream_event(&StreamEvent::Control(StreamControl {
        topic: StreamTopic::Thread("thr_1".into()),
        kind: StreamControlKind::Resync,
        reason: Some("cursor_ahead".into()),
    }));
    assert_eq!(canvas.last_seq, None);
    assert!(canvas.needs_rehydrate);

    // Switching threads resets workspace_root (even to None), last_seq, and needs_rehydrate.
    canvas.load_thread(&thr_2, vec![], vec![], vec![], None, None);
    assert_eq!(canvas.thread_id.as_deref(), Some("thr_2"));
    assert_eq!(canvas.workspace_root, None);
    assert_eq!(canvas.last_seq, None);
    assert!(!canvas.needs_rehydrate);

    let mut composer = ComposerState::new();
    composer.set_permission_mode(Some(PermissionMode::Supervised));
    composer.set_active_thread(Some("thr_1".into()));
    composer.on_run_started(&Run {
        id: "run_1".into(),
        thread_id: "thr_1".into(),
        state: RunState::Running,
        error: None,
        started_at: "2026-01-01T00:00:00Z".into(),
        ended_at: None,
    });
    assert!(composer.can_stop());
    composer.set_active_thread(Some("thr_2".into()));
    assert!(!composer.can_stop());
    assert!(!composer.sending);
    composer.on_run_started(&Run {
        id: "run_2".into(),
        thread_id: "thr_2".into(),
        state: RunState::Running,
        error: None,
        started_at: "2026-01-01T00:00:00Z".into(),
        ended_at: None,
    });
    composer.set_active_thread(None);
    assert!(composer.active_run_id.is_none());
    assert!(!composer.sending);
    assert_eq!(BTreeMap::<String, String>::new().len(), 0);
}

#[test]
fn windows_drive_confinement_and_posix_case_sensitivity() {
    let win_root = Some(r"C:\Repo");
    assert_eq!(
        resolve_file_target(r"C:\repo\src\lib.rs:10", win_root),
        Some(("src/lib.rs".into(), Some(10), None))
    );
    assert_eq!(
        resolve_file_target(r"C:/Repo\crates\ui\mod.rs:4:2", win_root),
        Some(("crates/ui/mod.rs".into(), Some(4), Some(2)))
    );
    assert_eq!(
        resolve_file_target("file:///c:/repo/src/main.rs#L7", win_root),
        Some(("src/main.rs".into(), Some(7), None))
    );
    assert!(resolve_file_target(r"C:\Windows\System32\drivers\etc\hosts", win_root).is_none());
    assert!(resolve_file_target(r"C:\Repo-sibling\secret.rs", win_root).is_none());
    assert!(resolve_file_target(r"D:\Repo\src\lib.rs", win_root).is_none());
    assert!(resolve_file_target(r"C:\Repo\..\Windows\win.ini", win_root).is_none());

    let refs = parse_file_references(
        r"Open `C:\repo\src\lib.rs:10` and ignore `C:\Windows\System32\drivers\etc\hosts`.",
        win_root,
    );
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].kind, FileRefKind::InlineCode);
    assert_eq!(refs[0].path, "src/lib.rs");
    assert_eq!(refs[0].line, Some(10));

    // POSIX stays case-sensitive.
    assert!(resolve_file_target("/Workspace/App/src/lib.rs", Some("/workspace/app")).is_none());
}

#[tokio::test]
async fn resilient_sse_does_not_reset_backoff_when_subscribe_fails() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let sub_calls = Arc::new(AtomicUsize::new(0));
    let sub_clone = Arc::clone(&sub_calls);

    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let sub_clone = Arc::clone(&sub_clone);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]);
                let target = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if target.starts_with("/api/stream/") {
                    sub_clone.fetch_add(1, Ordering::SeqCst);
                    let _ = socket.write_all(b"HTTP/1.1 503 Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy").await;
                    return;
                }
                let attempt_sub = sub_clone.load(Ordering::SeqCst);
                if attempt_sub >= 2 {
                    let _ = socket.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 4\r\nConnection: close\r\n\r\nauth").await;
                    return;
                }
                let frame =
                    "event: hello\ndata: {\"stream_id\":\"s1\",\"version\":1,\"epoch\":\"e1\"}\n\n";
                let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                let _ = socket.write_all(hdr.as_bytes()).await;
                let _ = socket.write_all(frame.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });

    let client = OrbyndClient::new(&format!("http://{addr}"), AuthCredentials::new("tok", None))
        .expect("client");
    let mut sse = ResilientSseStream::connect(
        client,
        ResilientSseConfig {
            path: "/api/stream".into(),
            initial_topics: vec!["thread:t1".into()],
            backoff: BackoffConfig {
                initial: Duration::from_millis(10),
                max: Duration::from_millis(40),
                multiplier: 2,
            },
        },
    );
    let mut attempts = Vec::new();
    while let Some(ev) = tokio::time::timeout(Duration::from_secs(3), sse.next_event())
        .await
        .expect("timeout")
    {
        match ev {
            ResilientEvent::Status(StreamStatus::Reconnecting { attempt, .. }) => {
                attempts.push(attempt);
            }
            ResilientEvent::Fatal {
                status: Some(401), ..
            } => break,
            _ => {}
        }
    }
    assert_eq!(attempts, vec![1, 2]);
}
