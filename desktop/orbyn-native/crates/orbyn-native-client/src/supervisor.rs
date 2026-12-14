//! `orbynd` process supervisor, startup JSON parser, and `service.json` discovery.
//!
//! Security invariant: `token` and `person_key` are NEVER passed via child-process
//! environment variables and are ALWAYS redacted from [`fmt::Debug`].

use std::fmt;
use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

const MAX_PREAMBLE_LINES: usize = 64;

use serde::Deserialize;
use thiserror::Error;
use url::Url;

use crate::auth::{AuthCredentials, OriginError, validate_loopback_http_url};
use crate::client::{ClientError, OrbyndClient};

/// Error returned when spawning, attaching to, or parsing startup output from `orbynd`.
#[derive(Debug, Error)]
pub enum SupervisorError {
    #[error("failed to parse orbynd startup JSON: {0}")]
    InvalidStartupJson(#[from] serde_json::Error),
    #[error("orbynd startup JSON missing non-empty token")]
    MissingToken,
    #[error("rejected non-loopback orbynd URL: {0}")]
    InvalidOrigin(#[from] OriginError),
    #[error("failed to spawn or read orbynd process: {0}")]
    Io(#[from] std::io::Error),
    #[error("orbynd exited before printing its startup JSON line")]
    PrematureExit,
    #[error("failed to construct orbynd HTTP client: {0}")]
    Client(#[from] ClientError),
}

#[derive(Deserialize)]
struct RawStartupLine {
    url: String,
    token: String,
    #[serde(default)]
    person_key: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
}

/// Parsed loopback endpoint and redacted credentials reported by `orbynd`.
#[derive(Clone)]
pub struct StartupInfo {
    pub url: Url,
    pub credentials: AuthCredentials,
    pub pid: Option<u32>,
}

impl fmt::Debug for StartupInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartupInfo")
            .field("url", &self.url.as_str())
            .field("credentials", &self.credentials)
            .field("pid", &self.pid)
            .finish()
    }
}

/// Parses a single `orbynd` startup JSON line (`{"url","token","person_key"?,"pid"?}`)
/// and enforces strict loopback `http` origin validation.
pub fn parse_startup_line(line: &str) -> Result<StartupInfo, SupervisorError> {
    let raw: RawStartupLine = serde_json::from_str(line.trim())?;
    let url = validate_loopback_http_url(&raw.url)?;
    if raw.token.trim().is_empty() {
        return Err(SupervisorError::MissingToken);
    }
    Ok(StartupInfo {
        url,
        credentials: AuthCredentials::new(raw.token, raw.person_key),
        pid: raw.pid,
    })
}

/// Reads and validates an existing `orbynd` `service.json` file.
pub fn read_service_file(path: &Path) -> Result<StartupInfo, SupervisorError> {
    let contents = std::fs::read_to_string(path)?;
    parse_startup_line(&contents)
}

/// Supervises an attached or locally spawned `orbynd` daemon.
///
/// Any spawned child process is killed and reaped cleanly when dropped.
pub struct OrbyndSupervisor {
    startup: StartupInfo,
    child: Option<Child>,
    child_stdin: Option<ChildStdin>,
}

impl fmt::Debug for OrbyndSupervisor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrbyndSupervisor")
            .field("startup", &self.startup)
            .field("owns_child", &self.child.is_some())
            .finish()
    }
}

impl OrbyndSupervisor {
    /// Attaches to an already-running `orbynd` instance without owning its lifecycle.
    pub fn attach(url: &str, credentials: AuthCredentials) -> Result<Self, SupervisorError> {
        let parsed = validate_loopback_http_url(url)?;
        if credentials.token().trim().is_empty() {
            return Err(SupervisorError::MissingToken);
        }
        Ok(Self {
            startup: StartupInfo {
                url: parsed,
                credentials,
                pid: None,
            },
            child: None,
            child_stdin: None,
        })
    }

    /// Attaches using a `service.json` file written by a running `orbynd`.
    pub fn attach_service_file(path: &Path) -> Result<Self, SupervisorError> {
        let startup = read_service_file(path)?;
        Ok(Self {
            startup,
            child: None,
            child_stdin: None,
        })
    }

    /// Spawns `orbynd` with piped stdin (so `--parent-stdin` binds lifetime to this supervisor),
    /// skips up to 64 non-JSON preamble lines until the startup JSON line (`{"url","token",...}`),
    /// and drains remaining stdout in a background thread so the child never blocks on a full pipe.
    ///
    /// Never passes `token` or `person_key` in the child environment.
    pub fn spawn(binary: &Path, args: &[&str]) -> Result<Self, SupervisorError> {
        let mut child = Command::new(binary)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let child_stdin = child.stdin.take();
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                drop(child_stdin);
                let _ = child.kill();
                let _ = child.wait();
                return Err(SupervisorError::PrematureExit);
            }
        };

        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut preamble_skipped = 0usize;

        let mut startup = loop {
            line.clear();
            let read = match reader.read_line(&mut line) {
                Ok(n) => n,
                Err(err) => {
                    drop(child_stdin);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(SupervisorError::Io(err));
                }
            };
            if read == 0 {
                drop(child_stdin);
                let _ = child.kill();
                let _ = child.wait();
                return Err(SupervisorError::PrematureExit);
            }

            let trimmed = line.trim();
            if !trimmed.starts_with('{') {
                if preamble_skipped < MAX_PREAMBLE_LINES {
                    preamble_skipped += 1;
                    continue;
                }
                let err = parse_startup_line(trimmed).unwrap_err();
                drop(child_stdin);
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }

            match parse_startup_line(trimmed) {
                Ok(parsed) => break parsed,
                Err(err) => {
                    drop(child_stdin);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(err);
                }
            }
        };

        if startup.pid.is_none() {
            startup.pid = Some(child.id());
        }

        // Drain remaining stdout so `orbynd` never blocks on a full pipe buffer.
        let _ = std::thread::Builder::new()
            .name("orbynd-stdout-drain".to_owned())
            .spawn(move || {
                let mut sink = String::new();
                while matches!(reader.read_line(&mut sink), Ok(n) if n > 0) {
                    sink.clear();
                }
            });

        Ok(Self {
            startup,
            child: Some(child),
            child_stdin,
        })
    }

    /// Returns the parsed startup metadata (credentials remain redacted in `Debug`).
    pub fn startup(&self) -> &StartupInfo {
        &self.startup
    }

    /// Returns `true` when this supervisor spawned and owns the `orbynd` child process.
    pub fn owns_child(&self) -> bool {
        self.child.is_some()
    }

    /// Checks whether the supervised `orbynd` loopback TCP endpoint is accepting connections
    /// within `timeout`, allowing callers to reject stale `service.json` files from dead processes.
    pub fn is_endpoint_reachable(&self, timeout: Duration) -> bool {
        let Ok(addrs) = self.startup.url.socket_addrs(|| None) else {
            return false;
        };
        addrs
            .into_iter()
            .any(|addr| TcpStream::connect_timeout(&addr, timeout).is_ok())
    }

    /// Builds a configured [`OrbyndClient`] targeting this supervised `orbynd`.
    pub fn client(&self) -> Result<OrbyndClient, SupervisorError> {
        Ok(OrbyndClient::new(
            self.startup.url.as_str(),
            self.startup.credentials.clone(),
        )?)
    }

    /// Explicitly stops and reaps any owned `orbynd` child process, closing piped stdin first.
    pub fn shutdown(&mut self) {
        drop(self.child_stdin.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for OrbyndSupervisor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_startup_json_and_redacts_debug() {
        let line =
            r#"{"url":"http://127.0.0.1:4321","token":"tok-abc","person_key":"pk-xyz","pid":999}"#;
        let info = parse_startup_line(line).expect("valid startup JSON");
        assert_eq!(info.url.as_str(), "http://127.0.0.1:4321/");
        assert_eq!(info.credentials.token(), "tok-abc");
        assert_eq!(info.credentials.person_key(), Some("pk-xyz"));
        assert_eq!(info.pid, Some(999));

        let dbg = format!("{info:?}");
        assert!(!dbg.contains("tok-abc"));
        assert!(!dbg.contains("pk-xyz"));
        assert!(dbg.contains("[redacted]"));
    }

    #[test]
    fn rejects_non_loopback_startup_urls_and_missing_token() {
        for bad in [
            r#"{"url":"https://evil.example:443","token":"tok"}"#,
            r#"{"url":"http://192.168.1.20:4321","token":"tok"}"#,
            r#"{"url":"http://127.0.0.1","token":"tok"}"#,
            r#"{"url":"http://127.0.0.1:4321","token":"   "}"#,
        ] {
            assert!(
                parse_startup_line(bad).is_err(),
                "must reject invalid startup payload: {bad}"
            );
        }
    }

    #[test]
    fn is_endpoint_reachable_detects_live_and_closed_loopback_ports() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("local_addr").port();
        let url = format!("http://127.0.0.1:{port}");
        let sup =
            OrbyndSupervisor::attach(&url, AuthCredentials::new("tok-live", None)).expect("attach");
        assert!(sup.is_endpoint_reachable(Duration::from_millis(250)));
        drop(listener);

        // Pick a closed non-ephemeral port so parallel tests binding `:0` cannot race on it.
        let closed_port = (1u16..=100)
            .find(|&p| {
                let addr = std::net::SocketAddr::from(([127, 0, 0, 1], p));
                TcpStream::connect_timeout(&addr, Duration::from_millis(20)).is_err()
            })
            .expect("closed non-ephemeral loopback port");
        let closed_url = format!("http://127.0.0.1:{closed_port}");
        let closed_sup =
            OrbyndSupervisor::attach(&closed_url, AuthCredentials::new("tok-closed", None))
                .expect("attach closed");
        assert!(!closed_sup.is_endpoint_reachable(Duration::from_millis(250)));
    }

    #[cfg(unix)]
    #[test]
    fn spawn_skips_non_json_preamble_lines_and_keeps_piped_stdin_open_until_shutdown() {
        let script = r#"
printf 'initializing orbynd...\n'
printf 'loading local config\n'
printf '{"url":"http://127.0.0.1:4321","token":"tok-pre","person_key":"pk-1"}\n'
cat >/dev/null
"#;
        let mut sup = OrbyndSupervisor::spawn(Path::new("/bin/sh"), &["-c", script])
            .expect("spawn with preamble");
        assert!(sup.owns_child());
        assert!(sup.child_stdin.is_some());
        assert_eq!(sup.startup().credentials.token(), "tok-pre");
        assert_eq!(sup.startup().credentials.person_key(), Some("pk-1"));

        // Child must still be alive because piped stdin has not been closed yet.
        let status = sup
            .child
            .as_mut()
            .expect("child present")
            .try_wait()
            .expect("try_wait");
        assert!(
            status.is_none(),
            "child should stay alive while stdin pipe is open"
        );

        sup.shutdown();
        assert!(!sup.owns_child());
        assert!(sup.child_stdin.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn drop_closes_piped_stdin_and_stops_spawned_child() {
        let script = r#"
printf '{"url":"http://127.0.0.1:4322","token":"tok-drop"}\n'
cat >/dev/null
"#;
        let sup =
            OrbyndSupervisor::spawn(Path::new("/bin/sh"), &["-c", script]).expect("spawn child");
        assert!(sup.owns_child());
        assert!(sup.child_stdin.is_some());
        drop(sup);
    }
}
