//! `orbynd` process supervisor, startup JSON parser, and `service.json` discovery.
//!
//! Security invariant: `token` and `person_key` are NEVER passed via child-process
//! environment variables and are ALWAYS redacted from [`fmt::Debug`].

use std::fmt;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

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
        })
    }

    /// Attaches using a `service.json` file written by a running `orbynd`.
    pub fn attach_service_file(path: &Path) -> Result<Self, SupervisorError> {
        let startup = read_service_file(path)?;
        Ok(Self {
            startup,
            child: None,
        })
    }

    /// Spawns `orbynd` and reads its first stdout JSON readiness line (`{"url","token",...}`).
    ///
    /// Never passes `token` or `person_key` in the child environment.
    pub fn spawn(binary: &Path, args: &[&str]) -> Result<Self, SupervisorError> {
        let mut child = Command::new(binary)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let stdout = child.stdout.take().ok_or(SupervisorError::PrematureExit)?;
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let read = match reader.read_line(&mut line) {
            Ok(n) => n,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SupervisorError::Io(err));
            }
        };
        if read == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SupervisorError::PrematureExit);
        }

        match parse_startup_line(&line) {
            Ok(mut startup) => {
                if startup.pid.is_none() {
                    startup.pid = Some(child.id());
                }
                Ok(Self {
                    startup,
                    child: Some(child),
                })
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(err)
            }
        }
    }

    /// Returns the parsed startup metadata (credentials remain redacted in `Debug`).
    pub fn startup(&self) -> &StartupInfo {
        &self.startup
    }

    /// Returns `true` when this supervisor spawned and owns the `orbynd` child process.
    pub fn owns_child(&self) -> bool {
        self.child.is_some()
    }

    /// Builds a configured [`OrbyndClient`] targeting this supervised `orbynd`.
    pub fn client(&self) -> Result<OrbyndClient, SupervisorError> {
        Ok(OrbyndClient::new(
            self.startup.url.as_str(),
            self.startup.credentials.clone(),
        )?)
    }

    /// Explicitly stops and reaps any owned `orbynd` child process.
    pub fn shutdown(&mut self) {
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
}
