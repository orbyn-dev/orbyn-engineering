use super::*;
use crate::sse::{BackoffConfig, ResilientEvent, ResilientSseConfig, ResilientSseStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[tokio::test]
async fn sends_bearer_and_person_key_headers_and_parses_server_info() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let n = socket.read(&mut buf).await.expect("read");
        let raw = String::from_utf8_lossy(&buf[..n]).to_string();

        let info = ServerInfo {
            version: "0.1.0-test".into(),
            remote: false,
            platform: "macos".into(),
            environment_label: "Local Mac".into(),
            environment_theme: None,
            channel: None,
            environment_icon: None,
            database_upgrade: None,
            crew_preview: Some(true),
            stream: Some(1),
        };
        let body = serde_json::to_string(&info).expect("serialize ServerInfo");
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket
            .write_all(response.as_bytes())
            .await
            .expect("write response");
        raw
    });

    let creds = AuthCredentials::new("bearer-tok-99", Some("person-key-77".into()));
    let client = OrbyndClient::new(&format!("http://{addr}"), creds).expect("client");

    let debug_str = format!("{client:?}");
    assert!(!debug_str.contains("bearer-tok-99"));
    assert!(!debug_str.contains("person-key-77"));
    assert!(debug_str.contains("[redacted]"));

    let info = client.info().await.expect("info");
    assert_eq!(info.version, "0.1.0-test");
    assert_eq!(info.environment_label, "Local Mac");
    assert_eq!(info.stream, Some(1));

    let raw_req = server.await.expect("server");
    let lower = raw_req.to_ascii_lowercase();
    assert!(raw_req.starts_with("GET /api/info HTTP/1.1"));
    assert!(lower.contains("authorization: bearer bearer-tok-99"));
    assert!(lower.contains("x-orbyn-person: person-key-77"));
}

#[tokio::test]
async fn streams_live_sse_events_over_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let _ = socket.read(&mut buf).await.expect("read");

        let body = "event: open\nid: 1\ndata: {\"id\":\"conn-1\"}\n\nevent: ping\ndata: ok\n\n";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket
            .write_all(response.as_bytes())
            .await
            .expect("write sse");
    });

    let client = OrbyndClient::new(
        &format!("http://{addr}"),
        AuthCredentials::new("sse-tok", None),
    )
    .expect("client");

    let mut stream = client.stream_events().await.expect("stream");
    let first = stream.next().await.expect("first item").expect("first ok");
    assert_eq!(first.event.as_deref(), Some("open"));
    assert_eq!(first.id.as_deref(), Some("1"));
    assert_eq!(first.data, "{\"id\":\"conn-1\"}");

    let second = stream
        .next()
        .await
        .expect("second item")
        .expect("second ok");
    assert_eq!(second.event.as_deref(), Some("ping"));
    assert_eq!(second.data, "ok");

    server.await.expect("server");
}

#[tokio::test]
async fn session_plan_round_trips_orbyn_contracts_type() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let n = socket.read(&mut buf).await.expect("read");
        let raw = String::from_utf8_lossy(&buf[..n]).to_string();

        let payload = r#"{"revision":3,"plan":null}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        );
        socket
            .write_all(response.as_bytes())
            .await
            .expect("write plan");
        raw
    });

    let client = OrbyndClient::new(&format!("http://{addr}"), AuthCredentials::new("tok", None))
        .expect("client");

    let plan = client.session_plan("thr_123").await.expect("session plan");
    assert!(plan.plan.is_none());
    assert_eq!(plan.revision, 3);

    let raw_req = server.await.expect("server");
    assert!(raw_req.starts_with("GET /api/threads/thr_123/session-plan HTTP/1.1"));
}

#[tokio::test]
async fn streams_multibyte_utf8_split_across_http_chunks() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let _ = socket.read(&mut buf).await.expect("read");

        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        socket.write_all(headers.as_bytes()).await.expect("headers");

        let part1 = b"data: key=\xE2\x8C";
        socket
            .write_all(format!("{:x}\r\n", part1.len()).as_bytes())
            .await
            .expect("c1h");
        socket.write_all(part1).await.expect("c1");
        socket.write_all(b"\r\n").await.expect("c1end");
        socket.flush().await.expect("flush1");

        let part2 = b"\x98K\n\n";
        socket
            .write_all(format!("{:x}\r\n", part2.len()).as_bytes())
            .await
            .expect("c2h");
        socket.write_all(part2).await.expect("c2");
        socket.write_all(b"\r\n0\r\n\r\n").await.expect("c2end");
        socket.flush().await.expect("flush2");
    });

    let client = OrbyndClient::new(&format!("http://{addr}"), AuthCredentials::new("tok", None))
        .expect("client");

    let mut stream = client.stream_events().await.expect("stream");
    let evt = stream
        .next()
        .await
        .expect("event")
        .expect("utf8 decoded cleanly");
    assert_eq!(evt.data, "key=⌘K");

    server.await.expect("server");
}

#[tokio::test]
async fn endpoint_rejects_external_origins_and_userinfo_before_network() {
    let client = OrbyndClient::new("http://127.0.0.1:43123", AuthCredentials::new("tok", None))
        .expect("client");

    assert!(matches!(
        client.endpoint("https://evil.example/api/info"),
        Err(ClientError::InvalidOrigin(OriginError::NonLoopbackHost))
    ));
    assert!(matches!(
        client.endpoint("http://127.0.0.1:9999/api/info"),
        Err(ClientError::InvalidOrigin(OriginError::NonLoopbackHost))
    ));
    assert!(matches!(
        client.endpoint("http://user:pass@127.0.0.1:43123/api/info"),
        Err(ClientError::InvalidOrigin(OriginError::NonLoopbackHost))
    ));

    let mut sse = ResilientSseStream::connect(
        client,
        ResilientSseConfig {
            path: "https://evil.example/api/stream".to_owned(),
            initial_topics: vec![],
            backoff: BackoffConfig::default(),
        },
    );
    let mut saw_fatal = false;
    while let Some(ev) = sse.next_event().await {
        if let ResilientEvent::Fatal { status: None, .. } = ev {
            saw_fatal = true;
            break;
        }
    }
    assert!(saw_fatal);
}
