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
        let text = response.text().await.unwrap_or_default();
        let value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(value);
        }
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
