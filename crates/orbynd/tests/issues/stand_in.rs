//! Shared raw HTTP/1.1 stand-in tracker server and GitLab issue fixture for `tests/issues`.

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone)]
pub(crate) struct Seen {
    pub(crate) method: String,
    pub(crate) target: String,
    #[allow(dead_code)]
    pub(crate) body: String,
}

impl Seen {
    pub(crate) fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or_default()
    }

    #[allow(dead_code)]
    pub(crate) fn query(&self) -> Option<&str> {
        self.target.split_once('?').map(|(_, q)| q)
    }

    #[allow(dead_code)]
    pub(crate) fn json(&self) -> Option<Value> {
        serde_json::from_str(&self.body).ok()
    }
}

#[allow(dead_code)]
pub(crate) enum Reply {
    Response { status: u16, body: Vec<u8> },
    DropSocket,
    TruncatedBody { partial: Vec<u8>, extra_len: usize },
}

impl Reply {
    pub(crate) fn json(value: &Value) -> Self {
        Self::Response {
            status: 200,
            body: value.to_string().into_bytes(),
        }
    }
}

pub(crate) struct StandIn {
    pub(crate) origin: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl StandIn {
    pub(crate) async fn start(handler: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<dyn Fn(&Seen) -> Reply + Send + Sync> = Arc::new(handler);
        let log = seen.clone();
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let log = log.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut chunk = [0u8; 2048];
                    let header_end = loop {
                        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break at + 4;
                        }
                        let count = stream.read(&mut chunk).await.unwrap_or(0);
                        if count == 0 {
                            return;
                        }
                        raw.extend_from_slice(&chunk[..count]);
                    };
                    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
                    let mut lines = head.split("\r\n");
                    let request_line = lines.next().unwrap_or_default();
                    let mut parts = request_line.split(' ');
                    let method = parts.next().unwrap_or_default().to_owned();
                    let target = parts.next().unwrap_or_default().to_owned();
                    let length = lines
                        .take_while(|line| !line.is_empty())
                        .filter_map(|line| line.split_once(':'))
                        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    while raw.len() < header_end + length {
                        let count = stream.read(&mut chunk).await.unwrap_or(0);
                        if count == 0 {
                            break;
                        }
                        raw.extend_from_slice(&chunk[..count]);
                    }
                    let end = (header_end + length).min(raw.len());
                    let body = String::from_utf8_lossy(&raw[header_end..end]).into_owned();
                    let request = Seen {
                        method,
                        target,
                        body,
                    };
                    log.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(request.clone());
                    match handler(&request) {
                        Reply::Response { status, body } => {
                            let response_head = format!(
                                "HTTP/1.1 {status} OK\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                                body.len(),
                            );
                            let _ = stream.write_all(response_head.as_bytes()).await;
                            let _ = stream.write_all(&body).await;
                        }
                        Reply::DropSocket => {}
                        Reply::TruncatedBody { partial, extra_len } => {
                            let declared = partial.len() + extra_len;
                            let response_head = format!(
                                "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {declared}\r\n\r\n"
                            );
                            let _ = stream.write_all(response_head.as_bytes()).await;
                            let _ = stream.write_all(&partial).await;
                        }
                    }
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { origin, seen, task }
    }

    pub(crate) fn seen(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) fn gitlab_issue_json(iid: u64, created_at: &str, updated_at: &str) -> Value {
    json!({
        "iid": iid,
        "id": 9000 + iid,
        "title": format!("Issue {iid}"),
        "state": "opened",
        "web_url": format!("https://gitlab.example.test/grp/proj/-/issues/{iid}"),
        "author": { "username": "ann" },
        "created_at": created_at,
        "updated_at": updated_at,
        "closed_at": null,
        "assignees": [],
        "labels": [],
        "user_notes_count": 0,
        "description": "Body",
    })
}
