//! Typed loopback-only `orbynd` HTTP & SSE client backed by `orbyn-contracts`.

use std::fmt;
use std::pin::Pin;
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use orbyn_contracts::{
    CrewDashboard, Project, ProjectCrewProfile, ServerInfo, SessionPlanState, Thread,
};
use reqwest::{Client, RequestBuilder, Response};
use serde::de::DeserializeOwned;
use thiserror::Error;
use url::Url;

use crate::auth::{AuthCredentials, OriginError, PERSON_KEY_HEADER, validate_loopback_http_url};
use crate::sse::{SseEvent, SseParser};

/// Boxed async stream of decoded [`SseEvent`]s from `GET /api/stream`.
pub type SseStream = Pin<Box<dyn Stream<Item = Result<SseEvent, ClientError>> + Send>>;

/// Error returned by [`OrbyndClient`].
#[derive(Debug, Error)]
pub enum ClientError {
    #[error("rejected non-loopback orbynd URL: {0}")]
    InvalidOrigin(#[from] OriginError),
    #[error("invalid endpoint URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("orbynd returned HTTP {status}: {body}")]
    UnexpectedStatus { status: u16, body: String },
    #[error("invalid UTF-8 in SSE stream: {0}")]
    Utf8(#[from] std::str::Utf8Error),
}

/// Async loopback-only client for `orbynd`.
#[derive(Clone)]
pub struct OrbyndClient {
    base_url: Url,
    credentials: AuthCredentials,
    http: Client,
    stream_http: Client,
}

impl fmt::Debug for OrbyndClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrbyndClient")
            .field("base_url", &self.base_url.as_str())
            .field("credentials", &self.credentials)
            .finish()
    }
}

impl OrbyndClient {
    /// Creates a new client after validating that `base_url` is a loopback `http` origin.
    pub fn new(base_url: &str, credentials: AuthCredentials) -> Result<Self, ClientError> {
        let _validated = validate_loopback_http_url(base_url)?;
        let normalized = format!("{}/", base_url.trim_end_matches('/'));
        let parsed = Url::parse(&normalized)?;

        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?;

        let stream_http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;

        Ok(Self {
            base_url: parsed,
            credentials,
            http,
            stream_http,
        })
    }

    /// Returns the validated loopback base URL.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    fn endpoint(&self, path: &str) -> Result<Url, ClientError> {
        Ok(self.base_url.join(path.trim_start_matches('/'))?)
    }

    fn authed(&self, builder: RequestBuilder) -> RequestBuilder {
        let builder = builder.bearer_auth(self.credentials.token());
        if let Some(person_key) = self.credentials.person_key() {
            builder.header(PERSON_KEY_HEADER, person_key)
        } else {
            builder
        }
    }

    /// `GET /api/info`
    pub async fn info(&self) -> Result<ServerInfo, ClientError> {
        let url = self.endpoint("/api/info")?;
        let resp = self.authed(self.http.get(url)).send().await?;
        parse_json(resp).await
    }

    /// `GET /api/projects`
    pub async fn list_projects(&self) -> Result<Vec<Project>, ClientError> {
        let url = self.endpoint("/api/projects")?;
        let resp = self.authed(self.http.get(url)).send().await?;
        parse_json(resp).await
    }

    /// `GET /api/threads`
    pub async fn list_threads(
        &self,
        project_id: Option<&str>,
        archived: bool,
    ) -> Result<Vec<Thread>, ClientError> {
        let mut url = self.endpoint("/api/threads")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(project_id) = project_id {
                pairs.append_pair("project_id", project_id);
            }
            if archived {
                pairs.append_pair("archived", "true");
            }
        }
        let resp = self.authed(self.http.get(url)).send().await?;
        parse_json(resp).await
    }

    /// `GET /api/threads/{thread_id}/session-plan`
    pub async fn session_plan(&self, thread_id: &str) -> Result<SessionPlanState, ClientError> {
        let mut url = self.endpoint("/api/threads")?;
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.push(thread_id);
            segments.push("session-plan");
        }
        let resp = self.authed(self.http.get(url)).send().await?;
        parse_json(resp).await
    }

    /// `GET /api/crew/dashboard`
    pub async fn crew_home(&self) -> Result<CrewDashboard, ClientError> {
        let url = self.endpoint("/api/crew/dashboard")?;
        let resp = self.authed(self.http.get(url)).send().await?;
        parse_json(resp).await
    }

    /// `GET /api/crew/projects/{project_id}/profile`
    pub async fn crew_profile(&self, project_id: &str) -> Result<ProjectCrewProfile, ClientError> {
        let mut url = self.endpoint("/api/crew/projects")?;
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.push(project_id);
            segments.push("profile");
        }
        let resp = self.authed(self.http.get(url)).send().await?;
        parse_json(resp).await
    }

    /// `GET /api/stream` — opens the live multiplexed SSE stream.
    pub async fn stream_events(&self) -> Result<SseStream, ClientError> {
        let url = self.endpoint("/api/stream")?;
        let resp = self
            .authed(self.stream_http.get(url))
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(ClientError::UnexpectedStatus { status, body });
        }

        let byte_stream = resp.bytes_stream();
        let event_stream = futures_util::stream::unfold(
            (
                byte_stream,
                SseParser::new(),
                Vec::<u8>::new(),
                std::collections::VecDeque::new(),
                false,
            ),
            |(mut bytes, mut parser, mut utf8_buf, mut pending, mut finished)| async move {
                loop {
                    if let Some(evt) = pending.pop_front() {
                        return Some((Ok(evt), (bytes, parser, utf8_buf, pending, finished)));
                    }
                    if finished {
                        return None;
                    }
                    match bytes.next().await {
                        Some(Ok(chunk)) => {
                            utf8_buf.extend_from_slice(&chunk);
                            match std::str::from_utf8(&utf8_buf) {
                                Ok(text) => {
                                    for evt in parser.push_chunk(text) {
                                        pending.push_back(evt);
                                    }
                                    utf8_buf.clear();
                                }
                                Err(err) if err.error_len().is_none() => {
                                    let valid_up_to = err.valid_up_to();
                                    if valid_up_to > 0
                                        && let Ok(prefix) =
                                            std::str::from_utf8(&utf8_buf[..valid_up_to])
                                    {
                                        for evt in parser.push_chunk(prefix) {
                                            pending.push_back(evt);
                                        }
                                    }
                                    utf8_buf.drain(..valid_up_to);
                                }
                                Err(err) => {
                                    finished = true;
                                    return Some((
                                        Err(ClientError::Utf8(err)),
                                        (bytes, parser, utf8_buf, pending, finished),
                                    ));
                                }
                            }
                        }
                        Some(Err(err)) => {
                            finished = true;
                            return Some((
                                Err(ClientError::Http(err)),
                                (bytes, parser, utf8_buf, pending, finished),
                            ));
                        }
                        None => {
                            finished = true;
                            if !utf8_buf.is_empty()
                                && let Err(err) = std::str::from_utf8(&utf8_buf)
                            {
                                return Some((
                                    Err(ClientError::Utf8(err)),
                                    (bytes, parser, utf8_buf, pending, finished),
                                ));
                            }
                            if let Some(evt) = parser.finish() {
                                pending.push_back(evt);
                            }
                        }
                    }
                }
            },
        );

        Ok(Box::pin(event_stream))
    }
}

async fn parse_json<T: DeserializeOwned>(resp: Response) -> Result<T, ClientError> {
    if resp.status().is_success() {
        Ok(resp.json::<T>().await?)
    } else {
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        Err(ClientError::UnexpectedStatus { status, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

        let client =
            OrbyndClient::new(&format!("http://{addr}"), AuthCredentials::new("tok", None))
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

            // "⌘" is 3 UTF-8 bytes: [0xE2, 0x8C, 0x98]. Split it across two chunked frames.
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
            socket.write_all(headers.as_bytes()).await.expect("headers");

            let part1 = b"data: key=\xE2\x8C";
            let chunk1_hdr = format!("{:x}\r\n", part1.len());
            socket.write_all(chunk1_hdr.as_bytes()).await.expect("c1h");
            socket.write_all(part1).await.expect("c1");
            socket.write_all(b"\r\n").await.expect("c1end");
            socket.flush().await.expect("flush1");

            let part2 = b"\x98K\n\n";
            let chunk2_hdr = format!("{:x}\r\n", part2.len());
            socket.write_all(chunk2_hdr.as_bytes()).await.expect("c2h");
            socket.write_all(part2).await.expect("c2");
            socket.write_all(b"\r\n0\r\n\r\n").await.expect("c2end");
            socket.flush().await.expect("flush2");
        });

        let client =
            OrbyndClient::new(&format!("http://{addr}"), AuthCredentials::new("tok", None))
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
}
