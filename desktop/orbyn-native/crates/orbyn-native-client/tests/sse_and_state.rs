use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{
    AuthState, EngineCapabilities, EngineCrewRole, EngineLimits, EngineStatus, EngineTier,
    InstallerKind, LimitWindow, LimitsOverview, ModelInfo, ModelOption, ModelOptionValue,
    NeedsYouList, PermissionMode, PooledWindow, Project, Run, RunState, Thread, ThreadLifecycle,
    VersionSupport,
};
use orbyn_native_client::api::{CrossProviderModelCatalog, EngineStatusWire, ProviderModelsGroup};
use orbyn_native_client::sse::{
    BackoffConfig, ResilientEvent, ResilientSseConfig, ResilientSseStream, StreamControlKind,
    StreamEvent, StreamStatus,
};
use orbyn_native_client::state::{
    CanvasTurnRole, ComposerState, FileRefKind, SidebarFilter, SidebarState, ThreadCanvasState,
    TraySummaryState, TrayThreadStatus, parse_file_references, resolve_file_target,
};
use orbyn_native_client::{AuthCredentials, OrbyndClient};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn read_req(
    socket: &mut tokio::net::TcpStream,
) -> (String, String, BTreeMap<String, String>, Vec<u8>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = socket.read(&mut tmp).await.expect("read");
        assert!(n > 0);
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.split("\r\n");
    let first = lines.next().expect("line");
    let mut parts = first.split_whitespace();
    let method = parts.next().expect("method").to_owned();
    let target = parts.next().expect("target").to_owned();
    let mut headers = BTreeMap::new();
    let mut clen = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_owned();
            if key == "content-length" {
                clen = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < clen {
        let n = socket.read(&mut tmp).await.expect("body");
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(clen);
    (method, target, headers, body)
}

fn sse_frame(event: &str, id: Option<&str>, data: &str) -> String {
    let mut out = format!("event: {event}\n");
    if let Some(id) = id {
        out.push_str(&format!("id: {id}\n"));
    }
    out.push_str(&format!("data: {data}\n\n"));
    out
}

#[tokio::test]
async fn resilient_sse_reconnect_resume_resync_and_view_model_reducers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let sub_requests: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let last_event_ids: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let sub_clone = Arc::clone(&sub_requests);
    let ids_clone = Arc::clone(&last_event_ids);

    tokio::spawn(async move {
        let conn_counter = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let (tx_sub, rx_sub) = tokio::sync::mpsc::channel::<()>(16);
        let rx_sub = Arc::new(tokio::sync::Mutex::new(rx_sub));
        while let Ok((mut socket, _)) = listener.accept().await {
            let sub_clone = Arc::clone(&sub_clone);
            let ids_clone = Arc::clone(&ids_clone);
            let conn_counter = Arc::clone(&conn_counter);
            let tx_sub = tx_sub.clone();
            let rx_sub = Arc::clone(&rx_sub);
            tokio::spawn(async move {
                let (method, target, headers, body) = read_req(&mut socket).await;
                if method == "POST" && target.ends_with("/subscribe") {
                    let parsed: Value = serde_json::from_slice(&body).expect("sub json");
                    sub_clone.lock().expect("lock").push(parsed);
                    socket.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.expect("204");
                    let _ = tx_sub.send(()).await;
                    return;
                }
                if method == "GET" && target == "/api/stream" {
                    let conn = conn_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    ids_clone
                        .lock()
                        .expect("lock")
                        .push(headers.get("last-event-id").cloned());
                    match conn {
                        1 => {
                            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.expect("hdr");
                            socket
                                .write_all(
                                    sse_frame(
                                        "hello",
                                        None,
                                        r#"{"stream_id":"s1","version":1,"epoch":"ep-1"}"#,
                                    )
                                    .as_bytes(),
                                )
                                .await
                                .expect("hello");
                            let mut rx = rx_sub.lock().await;
                            let _ = rx.recv().await;
                            let _ = rx.recv().await;
                            drop(rx);
                            let frames = [
                                sse_frame(
                                    "topic",
                                    Some("10"),
                                    r#"{"topic":"thread:thr_1","seq":1,"event":{"seq":1,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:01Z","event":{"type":"RUN_STARTED","threadId":"thr_1","runId":"run_1"}}}"#,
                                ),
                                sse_frame(
                                    "topic",
                                    Some("11"),
                                    r#"{"topic":"thread:thr_1","seq":2,"event":{"seq":2,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:02Z","event":{"type":"TEXT_MESSAGE_START","messageId":"m1","role":"assistant"}}}"#,
                                ),
                                sse_frame(
                                    "topic",
                                    Some("12"),
                                    r#"{"topic":"thread:thr_1","seq":3,"event":{"seq":3,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:03Z","event":{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","delta":"Look at [lib](src/lib.rs#L10C2) and @src/main.rs:5"}}}"#,
                                ),
                                sse_frame(
                                    "topic",
                                    Some("13"),
                                    r#"{"topic":"thread:thr_1","seq":4,"event":{"seq":4,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:04Z","event":{"type":"TOOL_CALL_START","toolCallId":"tc1","toolCallName":"bash"}}}"#,
                                ),
                                sse_frame(
                                    "topic",
                                    Some("14"),
                                    r#"{"topic":"thread:thr_1","seq":5,"event":{"seq":5,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:05Z","event":{"type":"TOOL_CALL_ARGS","toolCallId":"tc1","delta":"{\"cmd\":\"cargo test\"}"}}}"#,
                                ),
                                sse_frame(
                                    "topic",
                                    Some("15"),
                                    r#"{"topic":"thread:thr_1","seq":6,"event":{"seq":6,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:06Z","event":{"type":"TOOL_CALL_RESULT","messageId":"m_tc1","toolCallId":"tc1","content":"ok"}}}"#,
                                ),
                                sse_frame(
                                    "topic",
                                    Some("16"),
                                    r#"{"topic":"thread:thr_1","seq":7,"event":{"seq":7,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:07Z","event":{"type":"ACTIVITY_SNAPSHOT","messageId":"app_1","activityType":"approval","content":{"id":"app_1","thread_id":"thr_1","run_id":"run_1","kind":"command","summary":"Run cargo test","detail":{},"state":"pending","decided_by":null,"decided_at":null,"created_at":"2026-01-01T00:00:07Z","via":null}}}}"#,
                                ),
                                sse_frame(
                                    "topic",
                                    Some("17"),
                                    r#"{"topic":"crew-channel:thr_1","seq":1,"event":{"kind":"update","event":{"thread_id":"thr_1","state":"dispatched","bots":[],"timestamp":"2026-01-01T00:00:08Z","handoff":{"task_id":"task_1","sender_bot_id":"lead","recipient_bot_id":"builder"}}}}"#,
                                ),
                            ];
                            for f in frames {
                                socket.write_all(f.as_bytes()).await.expect("frame");
                            }
                            socket.flush().await.expect("flush");
                            drop(socket);
                        }
                        2 => {
                            socket.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy").await.expect("503");
                        }
                        3 => {
                            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.expect("hdr2");
                            socket
                                .write_all(
                                    sse_frame(
                                        "hello",
                                        None,
                                        r#"{"stream_id":"s2","version":1,"epoch":"ep-1"}"#,
                                    )
                                    .as_bytes(),
                                )
                                .await
                                .expect("hello2");
                            let mut rx = rx_sub.lock().await;
                            let _ = rx.recv().await;
                            let _ = rx.recv().await;
                            socket.write_all(sse_frame("topic", Some("18"), r#"{"topic":"thread:thr_1","control":"resync","reason":"cursor_ahead"}"#).as_bytes()).await.expect("resync");
                            let _ = rx.recv().await;
                            drop(rx);
                            socket.write_all(sse_frame("session_plan_updated", Some("19"), r#"{"thread_id":"thr_1","state":{"revision":2,"plan":null}}"#).as_bytes()).await.expect("plan");
                            socket.write_all(sse_frame("topic", Some("20"), r#"{"topic":"thread:thr_1","seq":8,"event":{"seq":8,"thread_id":"thr_1","run_id":"run_1","ts":"2026-01-01T00:00:09Z","event":{"type":"RUN_FINISHED","threadId":"thr_1","runId":"run_1","outcome":{"type":"success"}}}}"#).as_bytes()).await.expect("finish");
                            drop(socket);
                        }
                        _ => {
                            socket.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 4\r\nConnection: close\r\n\r\nauth").await.expect("401");
                        }
                    }
                }
            });
        }
    });

    let client = OrbyndClient::new(
        &format!("http://{addr}"),
        AuthCredentials::new("sse-tok", None),
    )
    .expect("client");
    let mut stream = ResilientSseStream::connect(
        client,
        ResilientSseConfig {
            path: "/api/stream".to_owned(),
            initial_topics: vec!["thread:thr_1".into(), "crew-channel:thr_1".into()],
            backoff: BackoffConfig {
                initial: Duration::from_millis(20),
                max: Duration::from_millis(80),
                multiplier: 2,
            },
        },
    );

    let proj: Project = serde_json::from_str(
        r#"{"id":"p1","name":"orbyn","path":"/workspace/app","trusted":true,"is_git":true,"created_at":"2026-01-01T00:00:00Z"}"#,
    ).expect("proj");
    let thr: Thread = serde_json::from_str(
        r#"{"id":"thr_1","project_id":"p1","title":"Investigate","engine":"claude","model":"sonnet","cwd":"/workspace/app","worktree":null,"skill_profile":null,"active_run":null,"last_run_state":null,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}"#,
    ).expect("thr");

    let mut sidebar = SidebarState::new();
    sidebar.set_projects(vec![proj]);
    sidebar.set_threads(vec![thr.clone()]);
    let mut canvas = ThreadCanvasState::new(Some("/workspace/app".into()));
    canvas.load_thread(&thr, vec![], vec![], vec![], None, None);
    let mut tray = TraySummaryState::new();
    tray.refresh_threads(std::slice::from_ref(&thr), &[]);

    let (mut saw_reconnect, mut saw_resync, mut saw_fatal_401) = (false, false, false);
    while let Some(item) = tokio::time::timeout(Duration::from_secs(5), stream.next_event())
        .await
        .expect("timeout")
    {
        match item {
            ResilientEvent::Status(StreamStatus::Reconnecting { .. }) => saw_reconnect = true,
            ResilientEvent::Event(ev) => {
                if matches!(&ev, StreamEvent::Control(c) if c.kind == StreamControlKind::Resync) {
                    saw_resync = true;
                }
                sidebar.apply_stream_event(&ev);
                canvas.apply_stream_event(&ev);
                tray.apply_stream_event(&ev);
            }
            ResilientEvent::Fatal {
                status: Some(401), ..
            } => {
                saw_fatal_401 = true;
                break;
            }
            _ => {}
        }
    }

    assert!(saw_reconnect && saw_resync && saw_fatal_401);
    let ids = last_event_ids.lock().expect("lock");
    assert_eq!(ids[0], None);
    assert_eq!(ids[2].as_deref(), Some("17"));

    let subs = sub_requests.lock().expect("lock");
    assert_eq!(subs.len(), 5);
    assert_eq!(subs[0]["last_seq"], Value::Null);
    assert_eq!(subs[2]["topic"], "thread:thr_1");
    assert_eq!(subs[2]["last_seq"], 7);
    assert_eq!(subs[2]["epoch"], "ep-1");
    assert_eq!(subs[4]["topic"], "thread:thr_1");
    assert_eq!(subs[4]["last_seq"], Value::Null);

    assert_eq!(canvas.messages.len(), 1);
    assert_eq!(canvas.messages[0].role, CanvasTurnRole::Assistant);
    assert_eq!(canvas.messages[0].file_refs.len(), 2);
    assert_eq!(canvas.messages[0].file_refs[0].path, "src/lib.rs");
    assert_eq!(canvas.messages[0].file_refs[0].line, Some(10));
    assert_eq!(canvas.messages[0].file_refs[0].col, Some(2));
    assert_eq!(canvas.tool_calls.len(), 1);
    assert_eq!(canvas.tool_calls[0].result.as_deref(), Some("ok"));
    assert_eq!(canvas.pending_approvals.len(), 1);
    assert_eq!(canvas.handoff_arcs.len(), 1);
    assert_eq!(canvas.handoff_arcs[0].recipient_bot_id, "builder");
    assert_eq!(canvas.session_plan.as_ref().map(|p| p.revision), Some(2));
    assert!(canvas.active_run_id.is_none());

    let item = sidebar.thread_item("thr_1").expect("item");
    assert!(item.unread && item.awaiting_approval && !item.running);
    assert_eq!(tray.recent_finished.len(), 1);
    assert_eq!(tray.recent_finished[0].status, TrayThreadStatus::Finished);
}

#[test]
fn sidebar_composer_tray_and_file_reference_security_edges() {
    let root = Some("/workspace/app");
    let text = concat!(
        "Check [main](src/main.rs#L42C3) and [abs](file:///workspace/app/src/lib.rs:10:2) ",
        "plus `crates/foo/src/bar.rs:15` and @src/client.rs:12. ",
        "Ignore file:///etc/passwd file:///workspace/app-sibling/secret.rs ",
        "`../secret.txt` `src/../../etc/passwd` file://evil.com/workspace/app/a.rs ",
        "a@b.com v1.2.3 127.0.0.1:8080 foo.bar() --flag https://example.com/src/main.rs"
    );
    let refs = parse_file_references(text, root);
    let summary: Vec<(&str, FileRefKind, Option<u32>, Option<u32>)> = refs
        .iter()
        .map(|r| (r.path.as_str(), r.kind, r.line, r.col))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("src/main.rs", FileRefKind::MarkdownLink, Some(42), Some(3)),
            ("src/lib.rs", FileRefKind::MarkdownLink, Some(10), Some(2)),
            (
                "crates/foo/src/bar.rs",
                FileRefKind::InlineCode,
                Some(15),
                None
            ),
            ("src/client.rs", FileRefKind::Mention, Some(12), None),
        ]
    );
    assert!(resolve_file_target("file:///workspace/app/a.rs", None).is_none());
    assert!(resolve_file_target("src/\nmain.rs", root).is_none());

    let mut sb = SidebarState::new();
    let t_old = Thread {
        id: "t_old".into(),
        project_id: "p1".into(),
        title: "Older".into(),
        engine: "claude".into(),
        model: None,
        cwd: "/r".into(),
        worktree: None,
        skill_profile: None,
        active_run: None,
        last_run_state: None,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        lifecycle: None,
        effort: None,
        options: BTreeMap::new(),
        goal: None,
        scratch: false,
        project_removed: false,
        removed_project_name: None,
        source: None,
        imported_at: None,
        profile_application: None,
    };
    let mut t_pinned = t_old.clone();
    t_pinned.id = "t_pin".into();
    t_pinned.title = "Pinned".into();
    t_pinned.lifecycle = Some(ThreadLifecycle {
        pinned_at: Some("2026-01-01T00:00:00Z".into()),
        archived_at: None,
        settled_at: None,
        snoozed_until: None,
        unread: false,
        auto_settle: None,
        position: 0.0,
        parent_thread_id: None,
        relation: None,
        permission_mode: PermissionMode::Supervised,
        woke_at: None,
        limit: None,
        visited_at: None,
        watching: false,
    });
    let mut t_arch = t_old.clone();
    t_arch.id = "t_arch".into();
    t_arch.title = "Archived".into();
    t_arch.lifecycle = t_pinned.lifecycle.clone().map(|mut l| {
        l.pinned_at = None;
        l.archived_at = Some("2026-01-02T00:00:00Z".into());
        l
    });
    sb.set_threads(vec![t_old, t_pinned, t_arch]);
    let groups = sb.groups();
    assert_eq!(groups[0].threads.len(), 2);
    assert_eq!(groups[0].threads[0].thread.id, "t_pin");
    sb.set_filter(SidebarFilter::Archived);
    assert_eq!(sb.groups()[0].threads[0].thread.id, "t_arch");
    sb.set_filter(SidebarFilter::All);
    sb.set_search_query("older");
    assert_eq!(sb.groups()[0].threads.len(), 1);
    sb.toggle_project_collapsed("p1");
    assert!(sb.groups()[0].collapsed);

    let mut comp = ComposerState::new();
    comp.set_catalog(CrossProviderModelCatalog {
        groups: vec![ProviderModelsGroup {
            engine: EngineStatusWire {
                status: EngineStatus {
                    id: "claude".into(),
                    name: "Claude".into(),
                    tier: EngineTier::Native,
                    capabilities: EngineCapabilities::default(),
                    installed: true,
                    path: None,
                    version: None,
                    auth: AuthState::LoggedIn,
                    installer: InstallerKind::Homebrew,
                    latest: None,
                    support: VersionSupport::Tested,
                    compatibility: None,
                    update_command: None,
                    manual_hint: None,
                    sign_in_command: None,
                    updating: false,
                    problem: None,
                    inherited_credentials: vec![],
                    endpoint_origin: None,
                    instance_of: None,
                    accent: None,
                    account: None,
                    start_issue: None,
                    crew_role: EngineCrewRole::Any,
                    crew_role_reason: None,
                },
                install_command: None,
            },
            source: "engine".into(),
            models: vec![ModelInfo {
                id: "sonnet".into(),
                label: "Sonnet".into(),
                description: None,
                is_default: true,
                custom: false,
                options: vec![ModelOption {
                    id: "effort".into(),
                    label: "Effort".into(),
                    values: vec![ModelOptionValue {
                        id: "high".into(),
                        label: "High".into(),
                        default: true,
                        description: None,
                    }],
                }],
                input_modalities: vec![],
                upgrade: None,
            }],
            options: vec![],
            remembered: None,
            error: None,
            fallback: false,
        }],
        entries: vec![],
    });
    assert!(!comp.can_send());
    comp.set_draft_text("Ship phase 2A");
    comp.queue_attachment("loc1", "a.png", "image/png", 10);
    assert!(!comp.can_send());
    comp.mark_attachment_uploaded("loc1", "att_99");
    assert!(comp.can_send());
    let start = comp.build_start_run().expect("start run");
    assert_eq!(start.attachment_ids, vec!["att_99"]);
    assert_eq!(start.model.as_deref(), Some("sonnet"));
    comp.on_run_started(&Run {
        id: "run_x".into(),
        thread_id: "t1".into(),
        state: RunState::Running,
        error: None,
        started_at: "2026-01-01T00:00:00Z".into(),
        ended_at: None,
    });
    assert!(comp.can_stop());

    let mut tray = TraySummaryState::new();
    tray.set_limits(&LimitsOverview {
        pooled: vec![PooledWindow {
            label: "5h".into(),
            window_minutes: Some(300),
            used_percent: 37.5,
            resets_at: Some("2026-01-01T05:00:00Z".into()),
            engines: vec!["claude".into()],
        }],
        engines: vec![EngineLimits {
            engine: "claude".into(),
            checked_at: "2026-01-01T00:00:00Z".into(),
            limits: serde_json::json!({}),
            windows: vec![LimitWindow {
                id: "primary".into(),
                label: "5h".into(),
                used_percent: 37.5,
                window_minutes: Some(300),
                resets_at: None,
            }],
            plan: Some("max".into()),
        }],
        unavailable: vec![],
    });
    tray.set_needs_you(&NeedsYouList {
        items: vec![],
        count: 2,
    });
    assert_eq!(tray.pending_needs_you_count, 2);
    assert_eq!(tray.usage_windows[0].used_percent, 37.5);
    assert_eq!(tray.usage_windows[0].remaining_percent, 62.5);
}
