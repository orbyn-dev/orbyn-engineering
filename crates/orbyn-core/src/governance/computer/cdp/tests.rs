use super::*;

#[tokio::test]
async fn navigation_observes_load_before_the_command_reply() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "Target.getTargets" => {
                    json!({"targetInfos": [{"type": "page", "targetId": "target"}]})
                }
                "Target.attachToTarget" => json!({"sessionId": "session"}),
                "Page.getFrameTree" => json!({"frameTree": {"frame": {"id": "main"}}}),
                "Page.navigate" => {
                    socket.send(Message::text(json!({"sessionId":"session", "method":"Page.loadEventFired", "params":{}}).to_string())).await.unwrap();
                    socket.send(Message::text(json!({"sessionId":"session", "method":"Page.lifecycleEvent", "params":{"frameId":"main", "loaderId":"old", "name":"load"}}).to_string())).await.unwrap();
                    socket.send(Message::text(json!({"sessionId":"session", "method":"Page.lifecycleEvent", "params":{"frameId":"main", "loaderId":"loader", "name":"load"}}).to_string())).await.unwrap();
                    json!({"frameId":"main", "loaderId":"loader"})
                }
                "Runtime.evaluate" => json!({"result":{"value":"http://example.test/"}}),
                _ => json!({}),
            };
            socket
                .send(Message::text(
                    json!({"id":request["id"], "result":result}).to_string(),
                ))
                .await
                .unwrap();
        }
    });
    let mut session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        session.navigate("http://example.test/"),
    )
    .await;
    drop(session);
    server.await.unwrap();
    assert_eq!(result.unwrap().unwrap()["url"], "http://example.test/");
}

#[test]
fn navigation_readiness_matches_its_frame_and_loader() {
    let load = |frame: &str, loader: &str| json!({"method":"Page.lifecycleEvent", "params":{"frameId":frame, "loaderId":loader, "name":"load"}});
    assert!(NavigationWait::new("main", Some("current")).observe(&load("main", "current")));
    assert!(!NavigationWait::new("main", Some("old")).observe(&load("main", "current")));
    assert!(!NavigationWait::new("main", Some("current")).observe(&load("child", "current")));
    let same = json!({"method":"Page.navigatedWithinDocument", "params":{"frameId":"main"}});
    assert!(NavigationWait::new("main", None).observe(&same));
    assert!(!NavigationWait::new("child", None).observe(&same));
    // A same-document event does not end a wait for a loader.
    assert!(!NavigationWait::new("main", Some("current")).observe(&same));
}

#[test]
fn navigation_follows_a_main_frame_redirect_to_its_new_loader() {
    let committed = |frame: &str, loader: &str, parent: Option<&str>| {
        let mut frame = json!({"id":frame, "loaderId":loader});
        if let Some(parent) = parent {
            frame["parentId"] = json!(parent);
        }
        json!({"method":"Page.frameNavigated", "params":{"frame":frame}})
    };
    let load = |loader: &str| json!({"method":"Page.lifecycleEvent", "params":{"frameId":"main", "loaderId":loader, "name":"load"}});
    let mut wait = NavigationWait::new("main", Some("first"));
    // An iframe's commit never moves the wait.
    assert!(!wait.observe(&committed("main", "frame", Some("parent"))));
    assert!(!wait.observe(&committed("child", "other", None)));
    assert!(!wait.observe(&committed("main", "first", None)));
    assert!(!wait.observe(&committed("main", "second", None)));
    assert!(!wait.observe(&load("first")));
    assert!(wait.observe(&load("second")));
}

#[tokio::test]
async fn navigation_waits_for_its_own_later_load_or_same_document_event() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let mut navigation = 0;
        while let Some(Ok(frame)) = socket.next().await {
            let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "Target.getTargets" => {
                    json!({"targetInfos":[{"type":"page","targetId":"target"}]})
                }
                "Target.attachToTarget" => json!({"sessionId":"session"}),
                "Page.getFrameTree" => json!({"frameTree":{"frame":{"id":"main"}}}),
                "Page.navigate" => {
                    navigation += 1;
                    let result = if navigation == 1 {
                        json!({"frameId":"main","loaderId":"new"})
                    } else {
                        json!({"frameId":"main"})
                    };
                    socket
                        .send(Message::text(
                            json!({"id":request["id"],"result":result}).to_string(),
                        ))
                        .await
                        .unwrap();
                    let unrelated = if navigation == 1 {
                        json!({"sessionId":"session","method":"Page.lifecycleEvent","params":{"frameId":"main","loaderId":"old","name":"load"}})
                    } else {
                        json!({"sessionId":"other","method":"Page.navigatedWithinDocument","params":{"frameId":"main"}})
                    };
                    socket
                        .send(Message::text(unrelated.to_string()))
                        .await
                        .unwrap();
                    assert!(
                        tokio::time::timeout(Duration::from_millis(50), socket.next())
                            .await
                            .is_err(),
                        "unrelated event completed navigation"
                    );
                    let matching = if navigation == 1 {
                        json!({"sessionId":"session","method":"Page.lifecycleEvent","params":{"frameId":"main","loaderId":"new","name":"load"}})
                    } else {
                        json!({"sessionId":"session","method":"Page.navigatedWithinDocument","params":{"frameId":"main"}})
                    };
                    socket
                        .send(Message::text(matching.to_string()))
                        .await
                        .unwrap();
                    continue;
                }
                "Runtime.evaluate" => json!({"result":{"value":"http://example.test/"}}),
                _ => json!({}),
            };
            socket
                .send(Message::text(
                    json!({"id":request["id"],"result":result}).to_string(),
                ))
                .await
                .unwrap();
        }
    });
    let mut session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    for url in ["http://example.test/", "http://example.test/#anchor"] {
        tokio::time::timeout(Duration::from_secs(3), session.navigate(url))
            .await
            .unwrap()
            .unwrap();
    }
    drop(session);
    server.await.unwrap();
}

#[test]
fn navigation_rejects_an_earlier_main_frame_commit_and_load() {
    let mut wait = NavigationWait::new("main", Some("requested"));
    let commit = |loader: &str| json!({"method":"Page.frameNavigated", "params":{"frame":{"id":"main", "loaderId":loader}}});
    let load = |loader: &str| json!({"method":"Page.lifecycleEvent", "params":{"frameId":"main", "loaderId":loader, "name":"load"}});
    // Neither a child nor a different frame can establish the requested commit.
    assert!(!wait.observe(&json!({"method":"Page.frameNavigated", "params":{"frame":{"id":"main", "parentId":"parent", "loaderId":"requested"}}})));
    assert!(!wait.observe(&json!({"method":"Page.frameNavigated", "params":{"frame":{"id":"other", "loaderId":"requested"}}})));
    assert!(!wait.observe(&commit("earlier")));
    assert!(
        !wait.observe(&load("earlier")),
        "an earlier navigation cannot make the requested navigation ready"
    );
    assert!(!wait.observe(&commit("requested")));
    assert!(wait.observe(&load("requested")));
}

#[test]
fn navigation_follows_multiple_redirect_commits_and_rejects_earlier_loads() {
    let mut wait = NavigationWait::new("main", Some("requested"));
    let commit = |loader: &str| json!({"method":"Page.frameNavigated", "params":{"frame":{"id":"main", "loaderId":loader}}});
    let load = |loader: &str| json!({"method":"Page.lifecycleEvent", "params":{"frameId":"main", "loaderId":loader, "name":"load"}});
    for loader in ["requested", "second", "third"] {
        assert!(!wait.observe(&commit(loader)));
    }
    assert!(!wait.observe(&load("requested")));
    assert!(!wait.observe(&load("second")));
    assert!(wait.observe(&load("third")));
}

#[tokio::test]
async fn navigation_ignores_old_commit_and_load_buffered_before_its_reply() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, sent_reply) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let mut sent = Some(sent);
        let mut released = Some(released);
        let mut read_early = false;
        while let Some(Ok(frame)) = socket.next().await {
            let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let signal = |method: &str, params: Value| {
                Message::text(
                    json!({"sessionId":"session","method":method,"params":params}).to_string(),
                )
            };
            let result = match request["method"].as_str().unwrap() {
                "Target.getTargets" => {
                    json!({"targetInfos":[{"type":"page","targetId":"target"}]})
                }
                "Target.attachToTarget" => json!({"sessionId":"session"}),
                "Page.getFrameTree" => json!({"frameTree":{"frame":{"id":"main"}}}),
                "Page.navigate" => {
                    socket
                        .send(signal(
                            "Page.frameNavigated",
                            json!({"frame":{"id":"main","loaderId":"earlier"}}),
                        ))
                        .await
                        .unwrap();
                    socket
                        .send(signal(
                            "Page.lifecycleEvent",
                            json!({"frameId":"main","loaderId":"earlier","name":"load"}),
                        ))
                        .await
                        .unwrap();
                    socket.send(Message::text(json!({"id":request["id"],"result":{"frameId":"main","loaderId":"requested"}}).to_string())).await.unwrap();
                    sent.take().unwrap().send(()).unwrap();

                    // The requested document cannot load until the test releases
                    // it. Still answer an early URL read so false readiness is visible.
                    let mut released = released.take().unwrap();
                    tokio::select! {
                        result = &mut released => result.unwrap(),
                        frame = socket.next() => {
                            let early: Value = serde_json::from_str(frame.unwrap().unwrap().to_text().unwrap()).unwrap();
                            assert_eq!(early["method"], "Runtime.evaluate");
                            read_early = true;
                            socket.send(Message::text(json!({"id":early["id"],"result":{"result":{"value":"http://example.test/earlier"}}}).to_string())).await.unwrap();
                            released.await.unwrap();
                        }
                    }
                    for event in [
                        signal(
                            "Page.frameNavigated",
                            json!({"frame":{"id":"main","loaderId":"requested"}}),
                        ),
                        signal(
                            "Page.lifecycleEvent",
                            json!({"frameId":"main","loaderId":"requested","name":"load"}),
                        ),
                    ] {
                        if socket.send(event).await.is_err() {
                            return read_early;
                        }
                    }
                    continue;
                }
                "Runtime.evaluate" => {
                    json!({"result":{"value":"http://example.test/requested"}})
                }
                _ => json!({}),
            };
            if socket
                .send(Message::text(
                    json!({"id":request["id"],"result":result}).to_string(),
                ))
                .await
                .is_err()
            {
                break;
            }
        }
        read_early
    });
    let mut session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    let mut navigation = tokio::spawn(async move {
        let result = session.navigate("http://example.test/requested").await;
        (session, result)
    });
    sent_reply.await.unwrap();
    let early = tokio::time::timeout(Duration::from_millis(100), &mut navigation)
        .await
        .ok();
    release.send(()).unwrap();
    let (session, result) = match early {
        Some(result) => result.unwrap(),
        None => tokio::time::timeout(Duration::from_secs(3), navigation)
            .await
            .unwrap()
            .unwrap(),
    };
    drop(session);
    let read_early = server.await.unwrap();
    assert!(
        !read_early,
        "the URL was read before the requested navigation loaded"
    );
    assert_eq!(result.unwrap()["url"], "http://example.test/requested");
}

#[tokio::test]
async fn navigation_that_redirects_before_load_is_ready_on_the_new_loader() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let mut navigation = 0;
        while let Some(Ok(frame)) = socket.next().await {
            let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let signal = |method: &str, params: Value| {
                Message::text(
                    json!({"sessionId":"session","method":method,"params":params}).to_string(),
                )
            };
            let result = match request["method"].as_str().unwrap() {
                "Target.getTargets" => {
                    json!({"targetInfos":[{"type":"page","targetId":"target"}]})
                }
                "Target.attachToTarget" => json!({"sessionId":"session"}),
                "Page.getFrameTree" => json!({"frameTree":{"frame":{"id":"main"}}}),
                "Page.navigate" => {
                    navigation += 1;
                    let reply = Message::text(
                        json!({"id":request["id"],"result":{"frameId":"main","loaderId":"first"}})
                            .to_string(),
                    );
                    let redirect = signal(
                        "Page.frameNavigated",
                        json!({"frame":{"id":"main","loaderId":"second","url":"http://example.test/next"}}),
                    );
                    let load = signal(
                        "Page.lifecycleEvent",
                        json!({"frameId":"main","loaderId":"second","name":"load"}),
                    );
                    let committed = signal(
                        "Page.frameNavigated",
                        json!({"frame":{"id":"main","loaderId":"first"}}),
                    );
                    // The redirect either follows the reply or beats it.
                    if navigation == 1 {
                        socket.send(reply).await.unwrap();
                        socket.send(committed).await.unwrap();
                        socket.send(redirect).await.unwrap();
                        socket.send(load).await.unwrap();
                    } else {
                        socket.send(committed).await.unwrap();
                        socket.send(redirect).await.unwrap();
                        socket.send(load).await.unwrap();
                        socket.send(reply).await.unwrap();
                    }
                    continue;
                }
                "Runtime.evaluate" => json!({"result":{"value":"http://example.test/next"}}),
                _ => json!({}),
            };
            socket
                .send(Message::text(
                    json!({"id":request["id"],"result":result}).to_string(),
                ))
                .await
                .unwrap();
        }
    });
    let mut session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    // Well inside LOAD_TIMEOUT: a wait on the first loader would stall for all of it.
    for _ in 0..2 {
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            session.navigate("http://example.test/start"),
        )
        .await
        .expect("a redirected navigation stalled until the load timeout")
        .unwrap();
        assert_eq!(result["url"], "http://example.test/next");
    }
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn browser_startup_failure_retains_the_childs_stderr() {
    // The Rust test runner refuses browser flags, so this needs no browser or engine.
    let dir = crate::testing::TempDir::new();
    let profile = dir.path().join("profile");
    let error = BrowserSession::launch(
        &std::env::current_exe().unwrap(),
        &profile,
        LaunchOptions::default(),
    )
    .await
    .err()
    .expect("the test runner cannot launch as a browser")
    .to_string();
    assert!(error.contains("exited before opening its debugging port"));
    assert!(error.contains("Unrecognized option"), "{error}");
}

#[tokio::test]
async fn navigation_during_dispatch_and_capture_is_seen_before_the_reply() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(text) = frame.to_text() else { continue };
            let request: Value = serde_json::from_str(text).unwrap();
            let method = request["method"].as_str().unwrap();
            let result = match method {
                "Target.getTargets" => {
                    json!({ "targetInfos": [{ "type": "page", "targetId": "target" }] })
                }
                "Target.attachToTarget" => json!({ "sessionId": "session" }),
                "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "main" } } }),
                "Runtime.evaluate" => json!({ "result": { "value": { "x": 10, "y": 20 } } }),
                "Page.captureScreenshot" => {
                    socket.send(Message::text(json!({ "sessionId": "session", "method": "Page.frameNavigated", "params": { "frame": { "id": "main", "url": "http://same/" } } }).to_string())).await.unwrap();
                    json!({ "data": "frame" })
                }
                "Input.dispatchMouseEvent" if request["params"]["type"] == "mousePressed" => {
                    socket.send(Message::text(json!({ "sessionId": "session", "method": "Page.frameStartedLoading", "params": { "frameId": "main" } }).to_string())).await.unwrap();
                    json!({})
                }
                _ => json!({}),
            };
            socket
                .send(Message::text(
                    json!({ "id": request["id"], "result": result }).to_string(),
                ))
                .await
                .unwrap();
        }
    });
    let mut session = BrowserSession::connect(&format!("ws://{address}"), None)
        .await
        .unwrap();
    let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let events = observed.clone();
    session.on_document_change(move || events.lock().unwrap().push("clear"));
    let before = session.document_generation();
    assert_eq!(session.click_point("button").await.unwrap(), (10.0, 20.0));
    assert!(
        session.document_generation() > before,
        "input caller must fence the changed document"
    );
    assert_eq!(*observed.lock().unwrap(), ["clear"]);
    assert_eq!(session.frame(60).await.unwrap(), "frame");
    observed.lock().unwrap().push("frame");
    assert_eq!(*observed.lock().unwrap(), ["clear", "clear", "frame"]);
    drop(session);
    server.await.unwrap();
}

#[test]
fn main_document_events_fence_links_and_same_url_reload_but_not_subframes() {
    let mut document = Document {
        frame: "main".into(),
        ..Document::default()
    };
    assert!(
        !document.note(
            &json!({ "method": "Page.frameStartedLoading", "params": { "frameId": "child" } })
        )
    );
    assert!(
        document.note(
            &json!({ "method": "Page.frameStartedLoading", "params": { "frameId": "main" } })
        )
    );
    assert_eq!(document.generation, 1);
    let committed = json!({ "method": "Page.frameNavigated", "params": { "frame": { "id": "main", "url": "http://fixture/" } } });
    assert!(document.note(&committed));
    assert!(
        document.note(&committed),
        "same URL still commits a new document"
    );
    assert_eq!(document.generation, 3);
    assert!(!document.note(&json!({ "method": "Page.frameNavigated", "params": { "frame": { "id": "child", "parentId": "main" } } })));
    assert!(document.note(
        &json!({ "method": "Page.navigatedWithinDocument", "params": { "frameId": "main" } })
    ));
    assert_eq!(document.generation, 4);
}

#[test]
fn only_bridge_events_are_kept_and_progress_coalesces() {
    let mut kept = Vec::new();
    keep_event(&mut kept, json!({ "method": "Page.frameNavigated" }));
    assert!(kept.is_empty(), "other events pass");
    let progress = |guid: &str, bytes: u64| {
        json!({ "method": "Browser.downloadProgress",
                "params": { "guid": guid, "receivedBytes": bytes } })
    };
    keep_event(&mut kept, progress("a", 1));
    keep_event(&mut kept, progress("b", 1));
    keep_event(&mut kept, progress("a", 2));
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[1].pointer("/params/receivedBytes"), Some(&json!(2)));
    for _ in 0..MAX_KEPT + 5 {
        keep_event(&mut kept, json!({ "method": "Page.fileChooserOpened" }));
    }
    assert_eq!(kept.len(), MAX_KEPT);
    keep_event(
        &mut kept,
        json!({ "method": "Runtime.consoleAPICalled", "params": { "type": "error" } }),
    );
    assert_eq!(kept.last().unwrap()["method"], "Runtime.consoleAPICalled");
}

#[test]
fn console_flood_preserves_pending_chooser_and_download_events() {
    let mut kept = Vec::new();
    keep_event(
        &mut kept,
        json!({ "method": "Page.fileChooserOpened", "params": { "backendNodeId": 7 } }),
    );
    keep_event(
        &mut kept,
        json!({ "method": "Browser.downloadWillBegin", "params": { "guid": "d1" } }),
    );
    for index in 0..(MAX_KEPT * 2) {
        keep_event(
            &mut kept,
            json!({
                "method": "Runtime.consoleAPICalled",
                "params": { "type": "log", "args": [{ "type": "number", "value": index }] }
            }),
        );
    }
    assert_eq!(kept.len(), MAX_KEPT);
    assert_eq!(kept[0]["method"], "Page.fileChooserOpened");
    assert_eq!(kept[1]["method"], "Browser.downloadWillBegin");
    assert_eq!(
        kept.last().unwrap().pointer("/params/args/0/value"),
        Some(&json!(MAX_KEPT * 2 - 1))
    );
}

#[test]
fn only_the_headless_shell_gets_the_gpu_switch() {
    let shell = Path::new("/x/chrome-headless-shell");
    let chrome = Path::new("/Applications/Google Chrome");
    assert_eq!(launch_flags(chrome, true, false), ["--headless=new"]);
    assert!(launch_flags(chrome, false, false).is_empty());
    let flags = launch_flags(shell, true, false);
    assert!(!flags.contains(&"--headless=new"), "a shell has one mode");
    assert_eq!(flags.contains(&"--in-process-gpu"), !cfg!(windows));
    assert!(launch_flags(chrome, true, true).contains(&"--in-process-gpu"));
}

fn history(current: u64, urls: &[&str]) -> HistoryState {
    let entries: Vec<Value> = urls
        .iter()
        .enumerate()
        .map(|(index, url)| json!({ "id": index + 10, "url": url }))
        .collect();
    read_history(&json!({ "currentIndex": current, "entries": entries }))
}

#[test]
fn history_never_leads_off_the_web() {
    let first = history(1, &["about:blank", "http://a/"]);
    assert!(!first.can_go_back, "the blank start page does not count");
    assert!(!first.can_go_forward);
    assert_eq!(first.url, "http://a/");
    let middle = history(2, &["about:blank", "http://a/", "http://b/", "http://c/"]);
    assert_eq!((middle.back, middle.forward), (Some(11), Some(13)));
    let around = history(2, &["http://a/", "data:text/html,x", "http://b/"]);
    assert_eq!(around.back, Some(10), "skips what is not a web page");
    assert_eq!(read_history(&json!({})), HistoryState::default());
}

#[test]
fn urls_are_web_only_and_lowercase_the_host() {
    assert_eq!(
        normalize_url(" HTTPS://Example.COM/Path?q=A ").unwrap(),
        "https://example.com/Path?q=A"
    );
    assert_eq!(normalize_url("http://a.test").unwrap(), "http://a.test/");
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "chrome://settings",
        "example.com",
    ] {
        assert!(normalize_url(bad).is_err(), "{bad}");
    }
}
