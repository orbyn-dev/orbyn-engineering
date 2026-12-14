//! Preview tabs in a real headless browser, and servers a thread started.
//!
//! The tab cases need a browser: they ask `support::browser_env` for one, and skip
//! with the reason when the run has none.

use crate::support;

use std::io::{BufRead, Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};
use support::{Options, Service, TempDir, setup};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn input_trace_requires_service_access_and_an_owned_tab() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let base = service.url.replacen("http", "ws", 1);
    for (token, expected) in [("wrong", 401), (service.token.as_str(), 404)] {
        let url = format!("{base}/ws/preview/{thread}/missing/pointer?token={token}");
        let error = tokio_tungstenite::connect_async(&url).await.unwrap_err();
        let tokio_tungstenite::tungstenite::Error::Http(response) = error else {
            panic!("expected HTTP rejection, got {error}");
        };
        assert_eq!(response.status().as_u16(), expected);
    }
    service.stop().await;
}

const PAGE: &str = "<!doctype html><title>t</title>\
<body style='margin:0;background:#fff'><button id=b style='width:400px;height:300px'>go</button>\
<script>document.getElementById('b').addEventListener('click',\
()=>{document.body.style.background='#f00';document.getElementById('b').remove()})</script>";

/// A one-page server, so the test needs no network.
/// Opens a dialog once it has loaded, which holds the page until it is answered.
const ALERT_PAGE: &str = "<script>setTimeout(() => alert('hi'), 1500)</script>";

/// A field to type into and a body long enough to scroll.
const FORM_PAGE: &str = "<!doctype html><title>f</title>\
<body style='margin:0'><input id=name placeholder='your name'>\
<div style='height:3000px'>tall</div></body>";

fn serve_page() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let snapshot_page = format!(
        "<!doctype html><title>snapshot</title><body>{}\
         <label for=email>Email address</label><input id=email>\
         <span id=full-name>Full name</span><input id=name aria-labelledby=full-name>\
         <input id=password type=password value=private>\
         <button id=fixed style='position:fixed;top:0;right:0'>Fixed</button>\
         <button id=hidden style='visibility:hidden'>Hidden</button>\
         <button id=duplicate>Duplicate first</button><button id=duplicate>Duplicate second</button>\
         <button id='trailing '>Trailing</button>\
         <section><div><div><div><div><div><button>First</button></div></div></div></div></div></section>\
         <section><div><div><div><div><div><button onclick=\"document.title='Second'\">Second</button></div></div></div></div></div></section>\
         <button id='{}'>Long</button><button id=short>Short</button></body>",
        "<p>intro</p>".repeat(151),
        "x".repeat(301),
    );
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            let page = if buffer.starts_with(b"GET /snapshot") {
                &snapshot_page
            } else if buffer.starts_with(b"GET /alert") {
                ALERT_PAGE
            } else if buffer.starts_with(b"GET /form") {
                FORM_PAGE
            } else {
                PAGE
            };
            let status = if buffer.starts_with(b"GET /missing") {
                "404 Not Found"
            } else {
                "200 OK"
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
                page.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    port
}

/// A port nothing listens on: bound, then let go.
fn closed_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A server that holds every request for `hold` before it answers.
fn slow_page(hold: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buffer = [0u8; 2048];
                let _ = stream.read(&mut buffer);
                std::thread::sleep(hold);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{PAGE}",
                    PAGE.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    port
}

const REFUSED: &str = "Nothing is listening on this port. The dev server may have stopped.";

#[tokio::test]
async fn a_page_nobody_answers_is_failed_with_its_reason_and_an_error_status_is_not() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let base = format!("/api/threads/{thread}/previews");
    let (code, tab) = service
        .send(
            &base,
            json!({ "url": format!("http://127.0.0.1:{port}/"), "width": 600, "height": 400 }),
        )
        .await;
    assert_eq!(code, 201, "{tab}");
    let id = tab["id"].as_str().unwrap();
    assert_eq!(tab["load"], "idle", "{tab}");
    assert!(tab.get("load_error").is_none(), "{tab}");

    // A refused connection is a failed load that names the address and why.
    let dead = format!("http://127.0.0.1:{}/", closed_port());
    let (code, failed) = service
        .send(&format!("{base}/{id}/navigate"), json!({ "url": dead }))
        .await;
    assert_eq!(code, 200, "{failed}");
    assert_eq!(failed["load"], "failed", "{failed}");
    assert_eq!(failed["load_error"]["url"], dead.as_str());
    assert_eq!(failed["load_error"]["code"], "net::ERR_CONNECTION_REFUSED");
    assert_eq!(failed["load_error"]["reason"], REFUSED);
    assert_eq!(service.json(&base).await[0]["load"], "failed");
    // The pump looks again after a second or so; the failure stays, naming the address asked for.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let later = service.json(&base).await;
    assert_eq!(later[0]["load"], "failed", "{later}");
    assert_eq!(later[0]["load_error"]["url"], dead.as_str(), "{later}");

    // An HTTP error page is a page: no card, no error.
    let (code, missing) = service
        .send(
            &format!("{base}/{id}/navigate"),
            json!({ "url": format!("http://127.0.0.1:{port}/missing") }),
        )
        .await;
    assert_eq!(code, 200, "{missing}");
    assert_eq!(missing["load"], "idle", "{missing}");
    assert!(missing.get("load_error").is_none(), "{missing}");
    service.stop().await;
}

#[tokio::test]
async fn an_agent_is_told_when_a_page_does_not_load() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let (code, _) = service
        .patch(&thread, json!({ "permission_mode": "full_access" }))
        .await;
    assert_eq!(code, 200);
    let port = serve_page();
    let mut seen = None;
    let mut call = async |name: &str, args: serde_json::Value| {
        service
            .admit(&thread, &format!("[mcp-call:{name}]{args}[/mcp-call]"))
            .await;
        let events = service
            .events_until(&thread, seen, |event| {
                event["event"]["type"] == "RUN_FINISHED"
            })
            .await;
        seen = events.last().unwrap()["seq"].as_i64();
        service.finished(&thread).await;
        support::text_of(&events)
    };
    let opened = call(
        "orbyn_preview_open",
        json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )
    .await;
    let id = {
        let reply = opened.rsplit("tool error=false ").next().unwrap().trim();
        serde_json::from_str::<serde_json::Value>(reply).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let dead = format!("http://127.0.0.1:{}/", closed_port());
    let text = call(
        "orbyn_preview_navigate",
        json!({ "tab_id": id, "url": dead }),
    )
    .await;
    assert!(
        text.contains("tool error=true"),
        "never reported as success: {text}"
    );
    assert!(text.contains(REFUSED), "{text}");
    assert!(text.contains(&dead), "{text}");
    // Opening a refused address is an error too, and leaves no tab behind to close.
    let refused = call("orbyn_preview_open", json!({ "url": dead })).await;
    assert!(refused.contains("tool error=true"), "{refused}");
    assert!(refused.contains(REFUSED), "{refused}");
    let listed = call("orbyn_preview_list", json!({})).await;
    assert!(
        listed.contains(&id),
        "the earlier tab is still there: {listed}"
    );
    assert_eq!(
        listed.matches("\"thread_id\"").count(),
        1,
        "only the earlier tab: {listed}"
    );
    call("orbyn_preview_close", json!({ "tab_id": id })).await;
    service.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_killed_service_leaves_no_browser_behind() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (mut service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let (code, tab) = service
        .send(
            &format!("/api/threads/{thread}/previews"),
            json!({ "url": format!("http://127.0.0.1:{port}/"), "width": 600, "height": 400 }),
        )
        .await;
    assert_eq!(code, 201, "{tab}");
    let below = support::descendants(service.child.id());
    assert!(!below.is_empty(), "the preview started no browser");
    // A kill gives the service no chance to close its browser; the test's own kill must.
    service.kill();
    for pid in below {
        assert!(!support::running(pid), "process {pid} outlived the service");
    }
}

#[tokio::test]
async fn a_slow_page_is_loading_until_it_answers_or_is_stopped() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let slow = slow_page(Duration::from_secs(2));
    // Held far longer than the stop is allowed to take, so only a real interruption can pass.
    let held = slow_page(Duration::from_secs(20));
    let base = format!("/api/threads/{thread}/previews");
    let (_, tab) = service
        .send(
            &base,
            json!({ "url": format!("http://127.0.0.1:{port}/"), "width": 600, "height": 400 }),
        )
        .await;
    let id = tab["id"].as_str().unwrap().to_owned();
    let go = |port: u16, path: &'static str| {
        let (service, base, id) = (&service, base.clone(), id.clone());
        async move {
            service
                .send(
                    &format!("{base}/{id}/navigate"),
                    json!({ "url": format!("http://127.0.0.1:{port}/{path}") }),
                )
                .await
        }
    };
    // While the page is held, the tab says it is loading; once it answers, it is idle.
    let (answered, listed) = tokio::join!(go(slow, "answers"), async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        service.json(&base).await
    });
    assert_eq!(listed[0]["load"], "loading", "{listed}");
    assert_eq!(answered.0, 200);
    assert_eq!(answered.1["load"], "idle", "{}", answered.1);

    // Stop ends a load that is still going and leaves the tab idle, with no error.
    let started = std::time::Instant::now();
    let (navigated, stopped) = tokio::join!(go(held, "again"), async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        let (code, body) = service.send(&format!("{base}/{id}/stop"), json!({})).await;
        assert_eq!(code, 200, "{body}");
        body
    });
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the navigation and Stop ended well before the held page would have answered: {:?}",
        started.elapsed()
    );
    assert_eq!(navigated.0, 200, "{}", navigated.1);
    assert_eq!(navigated.1["load"], "idle", "{}", navigated.1);
    assert_eq!(stopped["load"], "idle", "{stopped}");
    assert!(stopped.get("load_error").is_none(), "{stopped}");
    service.stop().await;
}

async fn next_frame<S>(socket: &mut S) -> String
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let wait = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message {
                return text.to_string();
            }
        }
        panic!("the stream ended");
    });
    wait.await.expect("no frame arrived")
}

fn decode(text: &str) -> Vec<u8> {
    let value = |byte: u8| match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u32, 0);
    for byte in text.bytes().filter(|byte| *byte != b'=') {
        bits = (bits << 6) | u32::from(value(byte));
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    out
}

/// Width and height from a JPEG's start-of-frame marker.
fn jpeg_size(bytes: &[u8]) -> (u32, u32) {
    let mut at = 2;
    while at + 9 < bytes.len() {
        let marker = bytes[at + 1];
        let length = usize::from(bytes[at + 2]) << 8 | usize::from(bytes[at + 3]);
        if (0xc0..=0xc2).contains(&marker) {
            let height = u32::from(bytes[at + 5]) << 8 | u32::from(bytes[at + 6]);
            let width = u32::from(bytes[at + 7]) << 8 | u32::from(bytes[at + 8]);
            return (width, height);
        }
        at += 2 + length;
    }
    panic!("no frame header");
}

async fn put_json(service: &Service, path: &str) -> u16 {
    service
        .client
        .delete(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test]
async fn preview_window_requires_its_owning_thread_and_an_attached_shell() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (mut desktop, thread) = setup(
        &dir,
        Options {
            args: vec!["--parent-stdin".into()],
            env: env.clone(),
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let base = format!("/api/threads/{thread}/previews");
    let (status, tab) = desktop
        .send(
            &base,
            json!({
                "url": format!("http://127.0.0.1:{port}/"), "width": 600, "height": 400
            }),
        )
        .await;
    assert_eq!(status, 201, "{tab}");
    let id = tab["id"].as_str().unwrap();
    let project = desktop.json(&format!("/api/threads/{thread}")).await["project_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let other = desktop.thread(&project, "codex").await;
    assert_eq!(
        desktop
            .post(&format!("/api/threads/{other}/previews/{id}/window"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        desktop
            .post(&format!("{base}/missing/window"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        desktop
            .post(&format!("/api/threads/missing/previews/{id}/window"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        desktop
            .post(&format!("{base}/{id}/window"))
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    let expected = json!({"type":"preview_window", "thread_id":thread, "tab_id":id});
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut line = String::new();
        loop {
            line.clear();
            if desktop.stdout.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if message["type"] == "preview_window" {
                let _ = sender.send(message);
                return;
            }
        }
    });
    assert_eq!(
        receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("no preview window message"),
        expected
    );

    let plain_dir = TempDir::new();
    let (plain, plain_thread) = setup(
        &plain_dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let plain_base = format!("/api/threads/{plain_thread}/previews");
    let (status, plain_tab) = plain
        .send(
            &plain_base,
            json!({
                "url": format!("http://127.0.0.1:{port}/"), "width": 600, "height": 400
            }),
        )
        .await;
    assert_eq!(status, 201, "{plain_tab}");
    let plain_id = plain_tab["id"].as_str().unwrap();
    assert_eq!(
        plain
            .post(&format!("{plain_base}/{plain_id}/window"))
            .send()
            .await
            .unwrap()
            .status(),
        422
    );
}

#[tokio::test]
async fn a_tab_streams_frames_and_a_person_must_take_it_to_click() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let base = format!("/api/threads/{thread}/previews");
    let (code, tab) = service
        .send(
            &base,
            json!({ "url": format!("http://127.0.0.1:{port}/"), "width": 600, "height": 400 }),
        )
        .await;
    assert_eq!(code, 201, "{tab}");
    assert_eq!(tab["control"], "none");
    let id = tab["id"].as_str().unwrap();
    let url = format!(
        "{}/ws/preview/{thread}/{id}?token={}",
        service.url.replacen("http", "ws", 1),
        service.token
    );
    let (mut socket, _) = connect_async(url).await.unwrap();
    let first = next_frame(&mut socket).await;
    assert!(first.starts_with("/9j/"), "a JPEG: {}", &first[..16]);
    let list = service.json(&base).await;
    assert_eq!(list[0]["viewers"], 1);

    let click = json!({ "kind": "click", "x": 100.0, "y": 100.0 });
    let (code, _) = service
        .send(&format!("{base}/{id}/input"), click.clone())
        .await;
    assert_eq!(code, 400, "watching gives no control");

    let (code, _) = service
        .send(&format!("{base}/{id}/recording"), json!({}))
        .await;
    assert_eq!(code, 204);
    let (code, held) = service
        .send(&format!("{base}/{id}/control"), json!({ "human": true }))
        .await;
    assert_eq!((code, held["control"].as_str()), (200, Some("human")));
    let (code, body) = service.send(&format!("{base}/{id}/input"), click).await;
    assert_eq!(code, 204, "{body}");
    let changed = next_frame(&mut socket).await;
    assert_ne!(changed, first, "the click changed the page");
    tokio::time::sleep(Duration::from_millis(500)).await;

    let stop = service
        .client
        .delete(format!("{}{base}/{id}/recording", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(stop.status(), 200);
    let recording: serde_json::Value = stop.json().await.unwrap();
    assert!(recording["frames"].as_u64().unwrap() >= 1, "{recording}");
    let folder = recording["path"].as_str().unwrap();
    let saved = std::fs::read(format!("{folder}/000000.jpg")).unwrap();
    assert_eq!(&saved[..3], [0xff, 0xd8, 0xff], "a real JPEG on disk");

    // Back, forward and size, on a second address of the same server.
    let step = |back: bool| json!({ "back": back });
    let history = format!("{base}/{id}/history");
    let (code, stayed) = service.send(&history, step(true)).await;
    assert_eq!(code, 200, "{stayed}");
    assert_eq!(
        stayed["can_go_back"], false,
        "the blank page does not count"
    );
    let (_, there) = service
        .send(
            &format!("{base}/{id}/navigate"),
            json!({ "url": format!("http://127.0.0.1:{port}/second") }),
        )
        .await;
    assert_eq!(there["can_go_back"], true);
    let (_, back) = service.send(&history, step(true)).await;
    assert_eq!(back["url"], format!("http://127.0.0.1:{port}/"));
    assert_eq!(back["can_go_forward"], true);
    let (_, forward) = service.send(&history, step(false)).await;
    assert_eq!(forward["url"], format!("http://127.0.0.1:{port}/second"));
    assert_eq!(forward["can_go_forward"], false);

    // Let a pre-resize frame queue, as it can for a slow viewer.
    tokio::time::sleep(Duration::from_millis(600)).await;

    let (code, resized) = service
        .send(
            &format!("{base}/{id}/resize"),
            json!({ "width": 320, "height": 240 }),
        )
        .await;
    assert_eq!(code, 200, "{resized}");
    assert_eq!(
        (resized["width"].as_u64(), resized["height"].as_u64()),
        (Some(320), Some(240))
    );
    // This is a test synchronization wait, not a product resize fix: the HTTP
    // response does not drain older frames already queued on the WebSocket.
    // Check decoded dimensions until the new viewport arrives, with one deadline
    // for the whole wait so a stream of stale frames cannot keep the test alive.
    // The deadline covers a loaded machine, where capture and encoding are slow.
    let mut last_size = None;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let framed = next_frame(&mut socket).await;
            let size = jpeg_size(&decode(&framed));
            last_size = Some(size);
            if size == (320, 240) {
                break;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no frame at the new size (320, 240); last size: {last_size:?}"));
    let (code, _) = service
        .send(
            &format!("{base}/{id}/resize"),
            json!({ "width": 0, "height": 240 }),
        )
        .await;
    assert_eq!(code, 400);

    assert_eq!(put_json(&service, &format!("{base}/{id}")).await, 204);
    assert_eq!(service.json(&base).await.as_array().unwrap().len(), 0);
    // The profile folder goes once the browser's process has ended, which a loaded
    // machine can put after the close request, so wait for it within a deadline.
    let profiles = dir.path().join("data/preview-profiles").join(id);
    for _ in 0..300 {
        if !profiles.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!profiles.exists(), "the profile goes with the tab");
    service.stop().await;
}

#[tokio::test]
async fn an_agent_records_a_page_in_its_own_tab() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let (code, _) = service
        .patch(&thread, json!({ "permission_mode": "full_access" }))
        .await;
    assert_eq!(code, 200);
    let port = serve_page();
    let mut seen = None;
    let mut call = async |name: &str, args: serde_json::Value| {
        service
            .admit(&thread, &format!("[mcp-call:{name}]{args}[/mcp-call]"))
            .await;
        let events = service
            .events_until(&thread, seen, |event| {
                event["event"]["type"] == "RUN_FINISHED"
            })
            .await;
        seen = events.last().unwrap()["seq"].as_i64();
        service.finished(&thread).await;
        let text = support::text_of(&events);
        assert!(text.contains("tool error=false"), "{name}: {text}");
        let reply = text.rsplit("tool error=false ").next().unwrap().trim();
        serde_json::from_str::<serde_json::Value>(reply).unwrap()
    };
    let tab = call(
        "orbyn_preview_open",
        json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )
    .await;
    let id = tab["id"].as_str().unwrap().to_owned();
    let listed = call("orbyn_preview_list", json!({})).await;
    assert_eq!(listed[0]["id"], id.as_str());
    call("orbyn_preview_recording_start", json!({ "tab_id": id })).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let done = call("orbyn_preview_recording_stop", json!({ "tab_id": id })).await;
    assert!(done["frames"].as_u64().unwrap() >= 1, "{done}");
    let moved = call(
        "orbyn_preview_navigate",
        json!({ "tab_id": id, "url": format!("http://127.0.0.1:{port}/two") }),
    )
    .await;
    assert_eq!(moved["can_go_back"], true);
    let back = call(
        "orbyn_preview_navigate",
        json!({ "tab_id": id, "back": true }),
    )
    .await;
    assert_eq!(back["url"], format!("http://127.0.0.1:{port}/"));
    let shown = call(
        "orbyn_preview_set_appearance",
        json!({ "tab_id": id, "appearance": "dark" }),
    )
    .await;
    assert_eq!(shown["appearance"], "dark");
    let status = call("orbyn_preview_status", json!({ "tab_id": id })).await;
    assert_eq!(status["id"], id.as_str());
    assert_eq!(status["appearance"], "dark");
    let none = call(
        "orbyn_preview_dialog",
        json!({ "tab_id": id, "accept": true }),
    )
    .await;
    assert_eq!(none["handled"], false);
    call(
        "orbyn_preview_navigate",
        json!({ "tab_id": id, "url": format!("http://127.0.0.1:{port}/alert") }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(2000)).await;
    let answered = call(
        "orbyn_preview_dialog",
        json!({ "tab_id": id, "accept": true }),
    )
    .await;
    assert_eq!(answered["handled"], true);
    call("orbyn_preview_close", json!({ "tab_id": id })).await;
    service.stop().await;
}

#[tokio::test]
async fn a_page_is_read_and_driven_by_an_agent() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let (code, _) = service
        .patch(&thread, json!({ "permission_mode": "full_access" }))
        .await;
    assert_eq!(code, 200);
    let port = serve_page();
    let mut seen = None;
    let mut call = async |name: &str, args: serde_json::Value| {
        service
            .admit(&thread, &format!("[mcp-call:{name}]{args}[/mcp-call]"))
            .await;
        let events = service
            .events_until(&thread, seen, |event| {
                event["event"]["type"] == "RUN_FINISHED"
            })
            .await;
        seen = events.last().unwrap()["seq"].as_i64();
        service.finished(&thread).await;
        let text = support::text_of(&events);
        assert!(text.contains("tool error=false"), "{name}: {text}");
        let reply = text.rsplit("tool error=false ").next().unwrap().trim();
        serde_json::from_str::<serde_json::Value>(reply).unwrap()
    };
    let tab = call(
        "orbyn_preview_open",
        json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )
    .await;
    let id = tab["id"].as_str().unwrap().to_owned();

    // The snapshot names the page's one control, with the text it shows.
    let snapshot = call("orbyn_preview_snapshot", json!({ "tab_id": id })).await;
    assert_eq!(snapshot["title"], "t");
    assert_eq!(snapshot["url"], format!("http://127.0.0.1:{port}/"));
    assert_eq!(snapshot["truncated"], false, "{snapshot}");
    let elements = snapshot["elements"].as_array().unwrap();
    assert_eq!(
        elements.len(),
        1,
        "the script tag is not a visible element: {snapshot}"
    );
    let button = elements
        .iter()
        .find(|element| element["name"] == "go")
        .unwrap_or_else(|| panic!("{snapshot}"));
    assert_eq!(button["role"], "button");
    assert_eq!(button["selector"], "#b");
    assert!(
        snapshot["text"].as_str().unwrap().contains("go"),
        "{snapshot}"
    );

    // A wait sees what is on the page now.
    let shown = call(
        "orbyn_preview_wait_for",
        json!({ "tab_id": id, "text": "go", "timeout_ms": 2000 }),
    )
    .await;
    assert_eq!(shown["found"], true, "{shown}");

    // The click runs in the page, which paints itself and drops the button.
    let clicked = call(
        "orbyn_preview_act",
        json!({ "tab_id": id, "action": "click", "selector": "#b" }),
    )
    .await;
    assert_eq!(clicked["clicked"], "#b");
    let gone = call(
        "orbyn_preview_wait_for",
        json!({ "tab_id": id, "selector": "#b", "timeout_ms": 400 }),
    )
    .await;
    assert_eq!(gone["found"], false, "the button is gone: {gone}");
    assert!(gone["waited_ms"].as_u64().unwrap() >= 300, "{gone}");
    let background = call(
        "orbyn_preview_evaluate",
        json!({ "tab_id": id, "expression": "document.body.style.background" }),
    )
    .await;
    assert_eq!(
        (
            background["truncated"].as_bool(),
            background["value"].as_str()
        ),
        (Some(false), Some("rgb(255, 0, 0)")),
        "{background}"
    );

    // Typing appends to the field, and a scroll moves the page.
    call(
        "orbyn_preview_navigate",
        json!({ "tab_id": id, "url": format!("http://127.0.0.1:{port}/form") }),
    )
    .await;
    let typed = call(
        "orbyn_preview_act",
        json!({ "tab_id": id, "action": "type", "selector": "#name", "text": "Ada" }),
    )
    .await;
    assert_eq!(typed["typed"], "Ada");
    let value = call(
        "orbyn_preview_evaluate",
        json!({ "tab_id": id, "expression": "document.getElementById('name').value" }),
    )
    .await;
    assert_eq!(value["value"], "Ada", "{value}");
    // The field is named from its placeholder and shows what it now holds.
    let filled = call("orbyn_preview_snapshot", json!({ "tab_id": id })).await;
    let field = filled["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["role"] == "textbox")
        .unwrap_or_else(|| panic!("{filled}"));
    assert_eq!(field["name"], "your name");
    assert_eq!(field["selector"], "#name");
    assert_eq!(field["value"], "Ada", "{filled}");
    let scrolled = call(
        "orbyn_preview_act",
        json!({ "tab_id": id, "action": "scroll", "dy": 600 }),
    )
    .await;
    assert_eq!(scrolled["scrolled"], 600.0, "{scrolled}");
    let top = call(
        "orbyn_preview_evaluate",
        json!({ "tab_id": id, "expression": "Math.round(window.scrollY)" }),
    )
    .await;
    assert!(top["value"].as_f64().unwrap() > 0.0, "{top}");

    call(
        "orbyn_preview_navigate",
        json!({ "tab_id": id, "url": format!("http://127.0.0.1:{port}/snapshot") }),
    )
    .await;
    let snapshot = call("orbyn_preview_snapshot", json!({ "tab_id": id })).await;
    assert_eq!(snapshot["truncated"], true, "the long selector was omitted");
    let controls = snapshot["elements"].as_array().unwrap();
    let named = |name: &str| controls.iter().find(|row| row["name"] == name).unwrap();
    assert_eq!(named("Email address")["selector"], "#email");
    assert_eq!(named("Full name")["selector"], "#name");
    assert_eq!(named("Fixed")["selector"], "#fixed");
    assert_eq!(named("Short")["selector"], "#short");
    assert!(controls.iter().all(|row| row["selector"] != "#hidden"));
    let password = controls
        .iter()
        .find(|row| row["selector"] == "#password")
        .unwrap();
    assert!(
        password.get("value").is_none(),
        "passwords stay out of snapshots"
    );
    assert_ne!(named("First")["selector"], named("Second")["selector"]);
    assert_ne!(
        named("Duplicate first")["selector"],
        named("Duplicate second")["selector"]
    );
    assert_eq!(named("Trailing")["selector"], "#trailing\\ ");
    call(
        "orbyn_preview_act",
        json!({ "tab_id": id, "action": "click", "selector": named("Second")["selector"] }),
    )
    .await;
    let title = call(
        "orbyn_preview_evaluate",
        json!({ "tab_id": id, "expression": "document.title" }),
    )
    .await;
    assert_eq!(
        title["value"], "Second",
        "the second selector clicks the second control"
    );

    // Slow selector preflight must consume the same budget as the polls. A late
    // CDP reply must also leave the next request usable after cancellation.
    call(
        "orbyn_preview_evaluate",
        json!({ "tab_id": id, "expression": "window.savedQuery = document.querySelector; document.querySelector = function(s) { const end = Date.now() + 1000; while (Date.now() < end) {} return window.savedQuery.call(this, s); }; true" }),
    )
    .await;
    let timeout = call(
        "orbyn_preview_wait_for",
        json!({ "tab_id": id, "selector": "#short", "timeout_ms": 20 }),
    )
    .await;
    assert_eq!(
        timeout["found"], false,
        "the selector read exceeded its budget"
    );
    assert!(timeout["waited_ms"].as_u64().unwrap() < 500, "{timeout}");
    call(
        "orbyn_preview_evaluate",
        json!({ "tab_id": id, "expression": "document.querySelector = window.savedQuery; true" }),
    )
    .await;
    let recovered = call(
        "orbyn_preview_wait_for",
        json!({ "tab_id": id, "selector": "#short", "timeout_ms": 2000 }),
    )
    .await;
    assert_eq!(
        recovered["found"], true,
        "late replies cannot consume the next call"
    );

    call("orbyn_preview_close", json!({ "tab_id": id })).await;
    service.stop().await;
}

#[tokio::test]
async fn preview_controls_refuse_an_unknown_tab_and_a_bad_size() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let base = format!("/api/threads/{thread}/previews");
    let (code, _) = service
        .send(&format!("{base}/none/history"), json!({ "back": true }))
        .await;
    assert_eq!(code, 404);
    let (code, _) = service
        .send(
            &format!("{base}/none/resize"),
            json!({ "width": 320, "height": 240 }),
        )
        .await;
    assert_eq!(code, 404);
    for (width, height) in [(0, 240), (320, 99), (5000, 240)] {
        let (code, _) = service
            .send(
                &format!("{base}/none/resize"),
                json!({ "width": width, "height": height }),
            )
            .await;
        assert_eq!(code, 400, "{width}x{height}");
        let (code, _) = service
            .send(
                &base,
                json!({ "url": "http://127.0.0.1:1/", "width": width, "height": height }),
            )
            .await;
        assert_eq!(code, 400, "{width}x{height}");
    }
    let (code, _) = service
        .send(&format!("{base}/none/history"), json!({}))
        .await;
    assert_eq!(code, 400);
    service.stop().await;
}

#[tokio::test]
async fn a_preview_refuses_other_schemes_and_an_untrusted_folder() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, false).await;
    let thread = service.thread(&project, "codex").await;
    let base = format!("/api/threads/{thread}/previews");
    let (code, _) = service
        .send(&base, json!({ "url": "http://127.0.0.1:1/" }))
        .await;
    assert_eq!(code, 403);
    let (code, _) = service
        .send(&format!("/api/projects/{project}/trust"), json!({}))
        .await;
    assert_eq!(code, 200);
    let (code, _) = service
        .send(&base, json!({ "url": "file:///etc/passwd" }))
        .await;
    assert!(code >= 400, "{code}");
    assert_eq!(service.json(&base).await.as_array().unwrap().len(), 0);
    service.stop().await;
}

/// A listener that holds for 30 seconds, from a program every machine of this kind has.
fn listener_in(cwd: &str) -> std::process::Child {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("powershell.exe");
        command.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$l=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0);$l.Start();Start-Sleep 30",
        ]);
        command
    } else {
        let mut command = std::process::Command::new("python3");
        command.args([
            "-c",
            "import socket,time;s=socket.socket();s.bind(('127.0.0.1',0));s.listen();time.sleep(30)",
        ]);
        command
    };
    command.current_dir(cwd).spawn().unwrap()
}

#[tokio::test]
async fn servers_are_those_running_from_the_checkout_and_only_they_can_be_stopped() {
    if cfg!(unix)
        && (std::process::Command::new("lsof")
            .arg("-v")
            .output()
            .is_err()
            || std::process::Command::new("python3")
                .arg("-V")
                .output()
                .is_err())
    {
        return;
    }
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let body = service.json(&format!("/api/threads/{thread}")).await;
    let checkout = body["cwd"].as_str().unwrap();
    let mut inside = listener_in(checkout);
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let mut outside = listener_in(elsewhere.to_str().unwrap());
    let path = format!("/api/threads/{thread}/servers");
    let row_of = |listed: &serde_json::Value, pid: u32| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pid"] == pid)
            .cloned()
    };
    let mut listed = serde_json::Value::Null;
    for _ in 0..200 {
        listed = service.json(&path).await;
        if row_of(&listed, inside.id()).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let row = row_of(&listed, inside.id()).unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(row["in_checkout"], true);
    assert!(row_of(&listed, outside.id()).is_none(), "{listed}");
    let (code, _) = service
        .send(&format!("{path}/{}/stop", outside.id()), json!({}))
        .await;
    assert_eq!(code, 404, "another folder's server is out of reach");
    assert!(outside.try_wait().unwrap().is_none());
    let (code, _) = service
        .send(&format!("{path}/{}/stop", inside.id()), json!({}))
        .await;
    assert_eq!(code, 204);
    let status = inside.wait().unwrap();
    assert!(!status.success(), "it was stopped before it finished");
    outside.kill().unwrap();
    let _ = outside.wait();
    service.stop().await;
}

#[tokio::test]
async fn a_tab_is_shown_as_asked_and_reads_an_element() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let base = format!("/api/threads/{thread}/previews");
    let (code, tab) = service
        .send(
            &base,
            json!({ "url": format!("http://127.0.0.1:{port}/"), "width": 600, "height": 400, "private": true }),
        )
        .await;
    assert_eq!(code, 201, "{tab}");
    assert_eq!(tab["private"], true);
    assert_eq!(tab["opened_by"], "person");
    assert_eq!(tab["title"], "t");
    let at = format!("{base}/{}", tab["id"].as_str().unwrap());

    let (code, view) = service
        .send(
            &format!("{at}/view"),
            json!({ "zoom": 2.0, "appearance": "dark", "mobile": true }),
        )
        .await;
    assert_eq!(code, 200, "{view}");
    assert_eq!(
        (view["zoom"].as_f64(), view["mobile"].as_bool()),
        (Some(2.0), Some(true))
    );
    let (code, _) = service
        .send(&format!("{at}/view"), json!({ "zoom": 9.0 }))
        .await;
    assert_eq!(code, 400);

    // The button is 400 wide and the page is at twice its size.
    let (code, picked) = service
        .send(&format!("{at}/pick"), json!({ "x": 100.0, "y": 100.0 }))
        .await;
    assert_eq!(code, 200, "{picked}");
    assert_eq!(picked["tag"], "button");
    assert_eq!(picked["selector"], "#b");
    assert_eq!(picked["text"], "go");

    let (code, _) = service
        .send(&format!("{at}/reload"), json!({ "hard": true }))
        .await;
    assert_eq!(code, 200);
    let (code, _) = service
        .send(
            &format!("{at}/clear"),
            json!({ "cookies": true, "cache": true }),
        )
        .await;
    assert_eq!(code, 204);
    service.stop().await;
}

#[tokio::test]
async fn a_named_profile_outlives_its_tab_and_holds_one_at_a_time() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let url = format!("http://127.0.0.1:{port}/");
    let base = format!("/api/threads/{thread}/previews");
    let (code, profile) = service
        .send("/api/browser-profiles", json!({ "name": "Work" }))
        .await;
    assert_eq!(code, 201, "{profile}");
    let id = profile["id"].as_str().unwrap();
    let (code, tab) = service
        .send(&base, json!({ "url": url, "profile": id }))
        .await;
    assert_eq!(code, 201, "{tab}");
    let (code, _) = service
        .send(&base, json!({ "url": url, "profile": id }))
        .await;
    assert_eq!(code, 400, "the browser has it locked");
    assert_eq!(
        service.json("/api/browser-profiles").await[0]["in_use"],
        true
    );
    let (code, _) = service
        .send(&format!("/api/browser-profiles/{id}/clear"), json!({}))
        .await;
    assert_eq!(code, 400, "not while a tab has it");

    let closed = service
        .client
        .delete(format!(
            "{}{base}/{}",
            service.url,
            tab["id"].as_str().unwrap()
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(closed.status(), 204);
    let folder = dir.path().join("data/browser-profiles").join(id);
    assert!(folder.exists(), "a named profile stays");
    // Windows releases a stopped browser's profile files a moment after its process
    // ends, so a clear that races the close is retried inside a deadline: the route
    // answers 500 while the folder is still held.
    let clear = format!("/api/browser-profiles/{id}/clear");
    let mut code = None;
    for _ in 0..300 {
        let (status, _) = service.send(&clear, json!({})).await;
        code = Some(status);
        if status == 204 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(code, Some(204), "the profile folder stayed held");
    assert!(!folder.exists());
    assert_eq!(
        service.json("/api/browser-profiles").await[0]["name"],
        "Work"
    );
    let gone = service
        .client
        .delete(format!("{}/api/browser-profiles/{id}", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), 204);
    assert_eq!(service.json("/api/browser-profiles").await, json!([]));
    service.stop().await;
}

#[tokio::test]
async fn a_crashed_browser_comes_back_on_its_page() {
    let Some(env) = support::browser_env(&[]) else {
        return;
    };
    let dir = TempDir::new();
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let port = serve_page();
    let base = format!("/api/threads/{thread}/previews");
    let (code, tab) = service
        .send(&base, json!({ "url": format!("http://127.0.0.1:{port}/") }))
        .await;
    assert_eq!(code, 201, "{tab}");
    let id = tab["id"].as_str().unwrap();
    let url = format!(
        "{}/ws/preview/{thread}/{id}?token={}",
        service.url.replacen("http", "ws", 1),
        service.token
    );
    let (mut socket, _) = connect_async(url).await.unwrap();
    next_frame(&mut socket).await;
    kill_browser(id);
    // The page didn't change, so only a working browser proves it came back.
    let mut working = false;
    for _ in 0..300 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (code, reloaded) = service
            .send(&format!("{base}/{id}/reload"), json!({}))
            .await;
        if code == 200 {
            working = reloaded["crashed"] == false;
            break;
        }
    }
    assert!(working, "the browser never came back");
    service.stop().await;
}

/// Ends the browser that has the tab's profile open, so the service has to start one again.
fn kill_browser(id: &str) {
    #[cfg(unix)]
    {
        let ended = std::process::Command::new("pkill")
            .args(["-9", "-f", &format!("preview-profiles/{id}")])
            .status()
            .unwrap();
        assert!(ended.success(), "no browser had the tab's profile");
    }
    #[cfg(windows)]
    {
        // A browser's command line names its profile folder; PowerShell finds the
        // process by that and stops it. Its own command line carries the same text,
        // so the process running it is left out of the match.
        let script = format!(
            "$found = @(Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId \
             -ne $PID -and $_.CommandLine -like '*preview-profiles*{id}*' }}); \
             if ($found.Count -eq 0) {{ exit 1 }}; \
             $found | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction Stop }}; \
             foreach ($p in $found) {{ try {{ Wait-Process -Id $p.ProcessId -Timeout 10 -ErrorAction Stop }} \
             catch [Microsoft.PowerShell.Commands.ProcessCommandException] {{ }} }}"
        );
        let ended = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .status()
            .unwrap();
        assert!(ended.success(), "no browser had the tab's profile");
    }
}

/// `POST .../rename` with the service token, and the key only when `key` is given.
async fn rename_profile(
    service: &Service,
    path: &str,
    name: &str,
    key: Option<&str>,
) -> (u16, Value) {
    let mut request = service.post(path).json(&json!({ "name": name }));
    if let Some(key) = key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_browser_profile_rename_is_person_only_and_updates_the_stored_name() {
    let dir = TempDir::new();
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
        },
    );
    let key = service
        .person_key
        .clone()
        .expect("a shell gets a person key");
    let (status, profile) = service
        .send("/api/browser-profiles", json!({ "name": "Work" }))
        .await;
    assert_eq!(status, 201, "{profile}");
    let id = profile["id"].as_str().unwrap().to_owned();
    let path = format!("/api/browser-profiles/{id}/rename");

    // The service token alone, or a wrong key, is refused and changes nothing.
    for key in [None, Some("wrong")] {
        let (status, answer) = rename_profile(&service, &path, "Nope", key).await;
        assert_eq!(
            (status, &answer["code"]),
            (403, &json!("person_required")),
            "{key:?}"
        );
    }
    assert_eq!(
        service.json("/api/browser-profiles").await[0]["name"],
        "Work"
    );

    // The right key trims the name and answers the profile as it is now.
    let (status, renamed) = rename_profile(&service, &path, "  Research  ", Some(&key)).await;
    assert_eq!(status, 200, "{renamed}");
    assert_eq!(renamed["id"], profile["id"]);
    assert_eq!(renamed["name"], "Research");
    assert_eq!(renamed["in_use"], false);
    assert_eq!(
        service.json("/api/browser-profiles").await[0]["name"],
        "Research"
    );

    let (status, answer) = rename_profile(
        &service,
        "/api/browser-profiles/missing/rename",
        "Research",
        Some(&key),
    )
    .await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["code"], "not_found");
    assert_eq!(answer["message"], "browser profile not found");

    // The same name rule as create: 1 to 64 characters and the same sentence.
    let sixty_five = "x".repeat(65);
    let (status, create_refusal) = service
        .send("/api/browser-profiles", json!({ "name": sixty_five }))
        .await;
    assert_eq!(status, 400, "{create_refusal}");
    assert_eq!(
        create_refusal["message"],
        "A profile name is 1 to 64 characters."
    );
    for name in ["", "   ", sixty_five.as_str()] {
        let (status, answer) = rename_profile(&service, &path, name, Some(&key)).await;
        assert_eq!(status, 400, "{name:?}: {answer}");
        assert_eq!(answer["message"], create_refusal["message"]);
    }

    for body in [json!({}), json!({ "name": 42 }), json!({ "name": null })] {
        let response = service
            .post(&path)
            .header("x-orbyn-person", key.as_str())
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let answer: Value = response.json().await.unwrap();
        assert_eq!(status, 400, "{body}: {answer}");
        assert_eq!(answer["code"], "invalid_input", "{body}: {answer}");
    }
    assert_eq!(
        service.json("/api/browser-profiles").await[0]["name"],
        "Research"
    );
    service.stop().await;
}

#[tokio::test]
async fn preview_console_clear_returns_not_found_for_missing_tab_and_requires_auth() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let url = format!(
        "{}/api/threads/{thread}/previews/missing/console",
        service.url
    );
    let unauth = service.client.delete(&url).send().await.unwrap();
    assert_eq!(unauth.status().as_u16(), 401);
    let missing = service
        .client
        .delete(&url)
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status().as_u16(), 404);
    service.stop().await;
}
