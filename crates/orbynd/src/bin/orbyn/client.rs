use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::Value;

use super::Cli;

/// How long `--wait` holds on for a run, and how often it looks.
pub(super) const WAIT_LIMIT: Duration = Duration::from_secs(60 * 60);
pub(super) const WAIT_POLL: Duration = Duration::from_millis(200);
pub(super) const REPAIR_HINT_BYTES: u64 = 1024 * 1024 * 1024;
/// How long a started service gets to say it is ready.
pub(super) const START_LIMIT: Duration = Duration::from_secs(20);
/// Set to `-`, this prints what would have opened. Anything else is the program to use.
pub(super) const OPENER_VARIABLE: &str = "ORBYN_OPENER";

/// A failure, with the exit code it ends in.
#[derive(Debug)]
pub(super) struct Failure {
    pub(super) message: String,
    pub(super) code: u8,
    pub(super) api_error: Option<Value>,
}

impl Failure {
    pub(super) fn with_code(code: u8, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code,
            api_error: None,
        }
    }

    pub(super) fn new(message: impl Into<String>) -> Self {
        Self::with_code(1, message)
    }

    /// A separate code, so a script can tell "nothing is running" from "it refused".
    pub(super) fn not_running(detail: &str) -> Self {
        let msg = format!("No Orbyn service is running{detail}. Start one with `orbyn serve`.");
        Self::with_code(2, msg)
    }
}

pub(super) type Outcome<T> = Result<T, Failure>;

pub(super) struct Service {
    pub(super) url: String,
    pub(super) token: String,
    client: reqwest::Client,
}

pub(super) fn data_dir(cli: &Cli) -> Outcome<PathBuf> {
    cli.data_dir
        .clone()
        .or_else(orbyn_core::app::default_data_dir)
        .ok_or_else(|| Failure::new("Set --data-dir: no app-data folder could be found."))
}

impl Service {
    pub(super) fn find(data: &Path) -> Outcome<Self> {
        let path = data.join("service.json");
        let text = std::fs::read_to_string(&path)
            .map_err(|_| Failure::not_running(&format!(" for {}", data.display())))?;
        let found: Value = serde_json::from_str(&text)
            .map_err(|_| Failure::new(format!("{} could not be read.", path.display())))?;
        let field = |key: &str| {
            found
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| Failure::new(format!("{} is incomplete.", path.display())))
        };
        Ok(Self {
            url: field("url")?,
            token: field("token")?,
            client: reqwest::Client::new(),
        })
    }

    pub(super) async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Outcome<Value> {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|_| Failure::not_running(" (the last one has stopped)"))?;
        let status = response.status();
        if status.is_success() {
            let text = response.text().await.map_err(|error| {
                Failure::new(format!("Could not read the service's response: {error}"))
            })?;
            return parse_success_body(status, &text);
        }
        let text = response.text().await.unwrap_or_default();
        let value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let message = value.get("message").and_then(Value::as_str);
        let mut failure = Failure::new(match (status, message) {
            (_, Some(message)) => message.to_owned(),
            (StatusCode::UNAUTHORIZED, None) => "The service refused this command.".to_owned(),
            (status, None) => format!("The service answered {status}."),
        });
        failure.api_error = Some(value);
        Err(failure)
    }

    pub(super) async fn get(&self, path: &str) -> Outcome<Value> {
        self.call(Method::GET, path, None).await
    }

    pub(super) async fn post(&self, path: &str, body: Value) -> Outcome<Value> {
        self.call(Method::POST, path, Some(body)).await
    }

    /// Waits for a thread's run to end, and returns how it ended.
    pub(super) async fn wait(&self, thread: &str) -> Outcome<String> {
        let started = Instant::now();
        loop {
            let body = self.get(&format!("/api/threads/{thread}")).await?;
            if body["active_run"].is_null() {
                return Ok(body["last_run_state"].as_str().unwrap_or("none").to_owned());
            }
            if started.elapsed() > WAIT_LIMIT {
                return Err(Failure::new("Gave up waiting for that run."));
            }
            tokio::time::sleep(WAIT_POLL).await;
        }
    }
}

pub(super) fn encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

pub(super) fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

pub(super) fn print_thread(thread: &Value) {
    let state = if thread["active_run"].is_null() {
        text_of(thread, "last_run_state")
    } else {
        "running"
    };
    println!(
        "{}\t{}\t{}\t{}",
        text_of(thread, "id"),
        if state.is_empty() { "idle" } else { state },
        text_of(thread, "engine"),
        text_of(thread, "title"),
    );
}

pub(super) fn print_project(project: &Value) {
    println!(
        "{}\t{}\t{}\t{}",
        text_of(project, "id"),
        if project["trusted"] == true {
            "trusted"
        } else {
            "untrusted"
        },
        text_of(project, "name"),
        text_of(project, "path"),
    );
}

/// Prints `value` as JSON, or through `text`.
pub(super) fn show(json_output: bool, value: &Value, text: impl FnOnce(&Value)) -> Outcome<()> {
    if json_output {
        let printed =
            serde_json::to_string_pretty(value).map_err(|error| Failure::new(error.to_string()))?;
        println!("{printed}");
    } else {
        text(value);
    }
    Ok(())
}

/// Ends a command that waited, failing unless the run completed.
pub(super) async fn finished(service: &Service, thread: &str, wait: bool) -> Outcome<()> {
    if !wait {
        return Ok(());
    }
    match service.wait(thread).await?.as_str() {
        "completed" => Ok(()),
        other => Err(Failure::new(format!("The run ended {other}."))),
    }
}

pub(super) fn usage(message: impl Into<String>) -> Failure {
    Failure::with_code(2, message)
}

fn parse_success_body(status: StatusCode, text: &str) -> Outcome<Value> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(text).map_err(|error| {
        Failure::new(format!(
            "The service returned invalid JSON ({status}): {error}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    async fn serve_once(raw_response: Vec<u8>) -> (Service, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = socket.read(&mut chunk).await.unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..read]);
            }
            socket.write_all(&raw_response).await.unwrap();
            let _ = socket.shutdown().await;
        });
        let service = Service {
            url: format!("http://{addr}"),
            token: "test-token".to_owned(),
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
        };
        (service, handle)
    }

    fn http_response(status_line: &str, content_type: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    #[tokio::test]
    async fn call_returns_null_for_empty_204_response() {
        let raw =
            b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
        let (service, handle) = serve_once(raw).await;
        let value = service
            .call(Method::POST, "/api/diagnostics/repair", None)
            .await
            .unwrap();
        handle.await.unwrap();
        assert_eq!(value, Value::Null);
    }

    #[tokio::test]
    async fn call_parses_valid_json_on_200_response() {
        let raw = http_response("200 OK", "application/json", r#"{"ok":true}"#);
        let (service, handle) = serve_once(raw).await;
        let value = service.get("/api/info").await.unwrap();
        handle.await.unwrap();
        assert_eq!(value, json!({ "ok": true }));
    }

    #[tokio::test]
    async fn call_rejects_malformed_json_on_200_response() {
        let raw = http_response("200 OK", "text/html", "<html>not json</html>");
        let (service, handle) = serve_once(raw).await;
        let failure = service.get("/api/info").await.unwrap_err();
        handle.await.unwrap();
        assert_eq!(failure.code, 1);
        assert!(
            failure.message.contains("invalid JSON"),
            "unexpected failure message: {}",
            failure.message
        );
    }

    #[tokio::test]
    async fn call_rejects_truncated_body_on_200_response() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{\"partial\":"
            .to_vec();
        let (service, handle) = serve_once(raw).await;
        let failure = service.get("/api/info").await.unwrap_err();
        handle.await.unwrap();
        assert_eq!(failure.code, 1);
        assert!(
            failure
                .message
                .contains("Could not read the service's response"),
            "unexpected failure message: {}",
            failure.message
        );
    }

    #[tokio::test]
    async fn call_preserves_status_error_for_non_json_500_response() {
        let raw = http_response("500 Internal Server Error", "text/plain", "boom");
        let (service, handle) = serve_once(raw).await;
        let failure = service.get("/api/info").await.unwrap_err();
        handle.await.unwrap();
        assert_eq!(failure.code, 1);
        assert_eq!(
            failure.message,
            "The service answered 500 Internal Server Error."
        );
    }
}
