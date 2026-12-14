//! Loopback `orbynd` discovery, optional bundled/env spawning, and `/api/info` + `/api/events`
//! SSE background worker for the Orbyn Native GPUI shell.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use orbyn_contracts::ServerInfo;
use orbyn_native_client::OrbyndSupervisor;
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

/// Live connection state of the native shell toward `orbynd`.
#[derive(Debug, Clone)]
pub enum ConnectionState {
    Connecting,
    Connected {
        endpoint: String,
        info: Box<ServerInfo>,
        sse_events: u64,
        last_event: Option<String>,
    },
    Disconnected {
        reason: String,
    },
}

impl ConnectionState {
    /// Returns `true` when attached to a healthy `orbynd` daemon.
    pub const fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    /// Concise status pill label shown in the titlebar.
    pub const fn status_label(&self) -> &'static str {
        match self {
            Self::Connected { .. } => "Connected",
            Self::Connecting => "Connecting…",
            Self::Disconnected { .. } => "Offline (Demo)",
        }
    }

    /// Compact summary string for sidebar/footer inspection.
    pub fn detail_summary(&self) -> String {
        match self {
            Self::Connected {
                endpoint,
                info,
                sse_events,
                ..
            } => format!("{} ({}) · {sse_events} SSE", info.version, endpoint),
            Self::Connecting => "Checking local service.json…".to_owned(),
            Self::Disconnected { reason } => reason.clone(),
        }
    }
}

/// Messages emitted by the background `orbynd` worker back to the GPUI shell view.
pub enum ShellDaemonEvent {
    Connected {
        endpoint: String,
        info: Box<ServerInfo>,
    },
    SseEvent {
        label: String,
    },
    Disconnected {
        reason: String,
    },
}

/// Returns ordered candidate paths for `orbynd`'s `service.json` discovery file.
pub fn default_service_file_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(explicit) = std::env::var("ORBYN_SERVICE_FILE")
        && !explicit.trim().is_empty()
    {
        candidates.push(PathBuf::from(explicit));
    }
    if let Ok(data_dir) = std::env::var("ORBYN_DATA_DIR")
        && !data_dir.trim().is_empty()
    {
        candidates.push(PathBuf::from(data_dir).join("service.json"));
    }

    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        let base = PathBuf::from(home).join("Library/Application Support");
        candidates.push(base.join("Orbyn/service.json"));
        candidates.push(base.join("orbyn/service.json"));
        candidates.push(base.join("Orbyn Engineering/service.json"));
        candidates.push(base.join("orbyn-engineering/service.json"));
    }

    #[cfg(target_os = "windows")]
    if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_appdata)
                .join("Orbyn")
                .join("service.json"),
        );
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            candidates.push(PathBuf::from(xdg).join("orbyn/service.json"));
        }
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(PathBuf::from(home).join(".local/share/orbyn/service.json"));
        }
    }

    candidates
}

/// Resolves a bundled `orbynd` binary relative to the running executable (for `.app` bundles).
pub fn bundled_orbynd_candidate() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    #[cfg(target_os = "windows")]
    let names = ["../Resources/bin/orbynd.exe", "orbynd.exe"];
    #[cfg(not(target_os = "windows"))]
    let names = ["../Resources/bin/orbynd"];

    for rel in names {
        let candidate = exe_dir.join(rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

const REACHABILITY_TIMEOUT: Duration = Duration::from_millis(250);

/// Attaches to the first candidate `service.json` whose loopback endpoint is actively reachable,
/// skipping unreadable or stale files left behind by dead processes.
pub(crate) fn attach_first_reachable_service_file(
    candidates: &[PathBuf],
) -> Option<OrbyndSupervisor> {
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        match OrbyndSupervisor::attach_service_file(path) {
            Ok(supervisor) => {
                if supervisor.is_endpoint_reachable(REACHABILITY_TIMEOUT) {
                    return Some(supervisor);
                }
                tracing::warn!(
                    path = %path.display(),
                    url = %supervisor.startup().url,
                    "ignoring stale service.json (endpoint unreachable)"
                );
            }
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "ignoring unreadable service.json");
            }
        }
    }
    None
}

/// Discovers a running `orbynd` via `service.json`, or spawns one from `ORBYND_BIN` or the
/// packaged bundle's `../Resources/bin/orbynd`.
pub fn discover_or_spawn_orbynd() -> Result<OrbyndSupervisor, String> {
    let candidates = default_service_file_candidates();
    if let Some(supervisor) = attach_first_reachable_service_file(&candidates) {
        return Ok(supervisor);
    }

    if let Ok(bin) = std::env::var("ORBYND_BIN")
        && !bin.trim().is_empty()
    {
        return OrbyndSupervisor::spawn(&PathBuf::from(bin), &["serve", "--parent-stdin"])
            .map_err(|err| format!("failed to spawn orbynd from ORBYND_BIN: {err}"));
    }

    if let Some(bundled) = bundled_orbynd_candidate() {
        return OrbyndSupervisor::spawn(&bundled, &["serve", "--parent-stdin"])
            .map_err(|err| format!("failed to spawn bundled orbynd: {err}"));
    }

    Err(
        "No running orbynd service.json found. Offline demo workspace active — start orbynd or set ORBYND_BIN / ORBYN_SERVICE_FILE, then click Reconnect."
            .to_owned(),
    )
}

/// Spawns the loopback `/api/info` + `/api/events` SSE task on `runtime`, returning an
/// [`tokio::task::AbortHandle`] so callers can abort cleanly on reconnect or drop.
pub fn spawn_daemon_worker(
    runtime: &Arc<Runtime>,
    supervisor_slot: Arc<Mutex<Option<OrbyndSupervisor>>>,
    tx: mpsc::UnboundedSender<ShellDaemonEvent>,
) -> tokio::task::AbortHandle {
    let join_handle = runtime.spawn(async move {
        let client_result = tokio::task::spawn_blocking(move || {
            let mut guard = supervisor_slot
                .lock()
                .map_err(|_| "internal supervisor lock poisoned".to_owned())?;
            if let Some(mut old) = guard.take() {
                old.shutdown();
            }
            let sup = discover_or_spawn_orbynd()?;
            let endpoint = sup.startup().url.as_str().trim_end_matches('/').to_owned();
            let client = sup.client().map_err(|err| err.to_string())?;
            *guard = Some(sup);
            Ok::<_, String>((endpoint, client))
        })
        .await
        .map_err(|err| format!("connection worker failed: {err}"))
        .and_then(|res| res);

        let (endpoint, client) = match client_result {
            Ok(pair) => pair,
            Err(reason) => {
                let _ = tx.send(ShellDaemonEvent::Disconnected { reason });
                return;
            }
        };

        let info = match client.info().await {
            Ok(info) => info,
            Err(err) => {
                let _ = tx.send(ShellDaemonEvent::Disconnected {
                    reason: format!("Failed to reach {endpoint}/api/info: {err}"),
                });
                return;
            }
        };

        let _ = tx.send(ShellDaemonEvent::Connected {
            endpoint,
            info: Box::new(info),
        });

        match client.stream_events().await {
            Ok(mut stream) => {
                let mut reported_disconnect = false;
                while let Some(item) = stream.next().await {
                    match item {
                        Ok(event) => {
                            let label = event.event.unwrap_or_else(|| "message".to_owned());
                            if tx.send(ShellDaemonEvent::SseEvent { label }).is_err() {
                                reported_disconnect = true;
                                break;
                            }
                        }
                        Err(err) => {
                            let _ = tx.send(ShellDaemonEvent::Disconnected {
                                reason: format!("SSE stream ended: {err}"),
                            });
                            reported_disconnect = true;
                            break;
                        }
                    }
                }
                if !reported_disconnect {
                    let _ = tx.send(ShellDaemonEvent::Disconnected {
                        reason: "SSE event stream closed by orbynd".to_owned(),
                    });
                }
            }
            Err(err) => {
                tracing::debug!(%err, "SSE stream unavailable after /api/info succeeded");
            }
        }
    });

    join_handle.abort_handle()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_stale_service_json_pointing_to_closed_loopback_port() {
        let stale_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stale");
        let stale_port = stale_listener.local_addr().expect("stale addr").port();
        drop(stale_listener);

        let live_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind live");
        let live_port = live_listener.local_addr().expect("live addr").port();

        let dir = std::env::temp_dir().join(format!(
            "orbyn-native-daemon-test-{}-{}",
            std::process::id(),
            stale_port
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let stale_path = dir.join("stale-service.json");
        let live_path = dir.join("live-service.json");

        std::fs::write(
            &stale_path,
            format!(r#"{{"url":"http://127.0.0.1:{stale_port}","token":"tok-stale"}}"#),
        )
        .expect("write stale service.json");
        std::fs::write(
            &live_path,
            format!(r#"{{"url":"http://127.0.0.1:{live_port}","token":"tok-live"}}"#),
        )
        .expect("write live service.json");

        // Stale candidate alone must return None so caller falls through to spawning orbynd.
        assert!(attach_first_reachable_service_file(std::slice::from_ref(&stale_path)).is_none());

        // Stale candidate followed by live candidate must skip stale and attach to live.
        let sup = attach_first_reachable_service_file(&[stale_path.clone(), live_path.clone()])
            .expect("should attach to live service.json after skipping stale");
        assert_eq!(sup.startup().credentials.token(), "tok-live");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
