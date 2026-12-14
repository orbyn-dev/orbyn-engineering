//! Loopback `orbynd` discovery, optional bundled/env spawning, and `/api/info` + `/api/events`
//! SSE background worker for the Orbyn Native GPUI shell.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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

/// Discovers a running `orbynd` via `service.json`, or spawns one from `ORBYND_BIN` or the
/// packaged bundle's `../Resources/bin/orbynd`.
pub fn discover_or_spawn_orbynd() -> Result<OrbyndSupervisor, String> {
    for path in default_service_file_candidates() {
        if path.is_file() {
            match OrbyndSupervisor::attach_service_file(&path) {
                Ok(supervisor) => return Ok(supervisor),
                Err(err) => {
                    tracing::warn!(path = %path.display(), %err, "ignoring unreadable service.json");
                }
            }
        }
    }

    if let Ok(bin) = std::env::var("ORBYND_BIN")
        && !bin.trim().is_empty()
    {
        return OrbyndSupervisor::spawn(&PathBuf::from(bin), &["serve"])
            .map_err(|err| format!("failed to spawn orbynd from ORBYND_BIN: {err}"));
    }

    if let Some(bundled) = bundled_orbynd_candidate() {
        return OrbyndSupervisor::spawn(&bundled, &["serve"])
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
