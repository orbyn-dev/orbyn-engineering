//! Authenticated NDJSON Unix domain socket RPC server for `orbyn-computer-helper`.

#![cfg(unix)]

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use orbyn_computer::{
    DesktopDriver, FrameReadError, HelperErrorKind, HelperEvent, HelperRequest,
    HelperRequestEnvelope, HelperResponseEnvelope, HelperResult, MAX_HELPER_FRAME_BYTES,
    encode_ndjson_line, read_bounded_line,
};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::dispatch::{SharedState, authenticate_hello, dispatch_authenticated};
use crate::permissions::PermissionBackend;
use crate::safety::SafetyBackend;
use crate::unix_socket::{BoundUnixListener, is_parent_alive, verify_peer_same_uid};

const DEFAULT_PARENT_POLL_INTERVAL: Duration = Duration::from_secs(1);
const EVENT_BROADCAST_CAPACITY: usize = 256;
const CLIENT_OUTBOUND_QUEUE: usize = 128;
const MAX_CONCURRENT_CONNECTIONS: usize = 32;
const MAX_IN_FLIGHT_RPCS_PER_CONN: usize = 32;
const PRE_AUTH_MAX_FRAME_BYTES: usize = 8 * 1024;
const AUTH_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_FAILED_AUTH_ATTEMPTS: usize = 3;
const WRITE_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Configuration for [`HelperServer`].
#[derive(Clone)]
pub struct HelperServerConfig {
    pub socket_path: PathBuf,
    pub auth_token: String,
    pub parent_pid: Option<u32>,
    pub parent_poll_interval: Duration,
    pub idle_timeout: Option<Duration>,
    pub max_frame_bytes: usize,
}

impl fmt::Debug for HelperServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HelperServerConfig")
            .field("socket_path", &self.socket_path)
            .field("auth_token", &"<redacted>")
            .field("parent_pid", &self.parent_pid)
            .field("parent_poll_interval", &self.parent_poll_interval)
            .field("idle_timeout", &self.idle_timeout)
            .field("max_frame_bytes", &self.max_frame_bytes)
            .finish()
    }
}

impl HelperServerConfig {
    pub fn new(socket_path: impl Into<PathBuf>, auth_token: impl Into<String>) -> Self {
        Self {
            socket_path: socket_path.into(),
            auth_token: auth_token.into(),
            parent_pid: None,
            parent_poll_interval: DEFAULT_PARENT_POLL_INTERVAL,
            idle_timeout: None,
            max_frame_bytes: MAX_HELPER_FRAME_BYTES,
        }
    }
}

/// Live handle to a spawned [`HelperServer`].
pub struct HelperServerHandle {
    socket_path: PathBuf,
    shutdown_tx: watch::Sender<bool>,
    join_handle: JoinHandle<()>,
}

impl HelperServerHandle {
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn shutdown_trigger(&self) -> watch::Sender<bool> {
        self.shutdown_tx.clone()
    }

    pub fn request_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.join_handle.await;
    }

    pub async fn wait(self) {
        let _ = self.join_handle.await;
    }
}

/// Reusable UDS IPC server dispatching [`HelperRequest`] calls and streaming [`HelperEvent`]s.
pub struct HelperServer {
    config: HelperServerConfig,
    driver: Arc<dyn DesktopDriver>,
    permissions: Arc<dyn PermissionBackend>,
    safety: Arc<dyn SafetyBackend>,
}

impl HelperServer {
    pub fn new(
        config: HelperServerConfig,
        driver: Arc<dyn DesktopDriver>,
        permissions: Arc<dyn PermissionBackend>,
        safety: Arc<dyn SafetyBackend>,
    ) -> Self {
        Self {
            config,
            driver,
            permissions,
            safety,
        }
    }

    /// Binds the hardened Unix domain socket immediately and spawns the async accept loop.
    pub fn bind_and_spawn(self) -> io::Result<HelperServerHandle> {
        if self.config.auth_token.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "helper auth_token must not be empty",
            ));
        }

        let bound = BoundUnixListener::bind(&self.config.socket_path)?;
        let socket_path = bound.socket_path().to_path_buf();
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (events_tx, _) = broadcast::channel(EVENT_BROADCAST_CAPACITY);
        let conn_semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));

        let shared = Arc::new(SharedState {
            auth_token: self.config.auth_token,
            max_frame_bytes: self.config.max_frame_bytes,
            driver: self.driver,
            permissions: self.permissions,
            safety: self.safety,
            events_tx,
            shutdown_tx: shutdown_tx.clone(),
            authenticated_connections: AtomicUsize::new(0),
        });

        let safety_forwarder = spawn_safety_forwarder(&shared, &shutdown_tx);
        let parent_watcher = self.config.parent_pid.map(|parent_pid| {
            spawn_parent_watcher(
                parent_pid,
                self.config.parent_poll_interval,
                shutdown_tx.clone(),
            )
        });

        let idle_timeout = self.config.idle_timeout;
        let join_handle = tokio::spawn(async move {
            let mut conn_tasks: Vec<JoinHandle<()>> = Vec::new();
            let mut idle_deadline = idle_timeout.map(|d| tokio::time::Instant::now() + d);

            loop {
                if *shutdown_rx.borrow() {
                    break;
                }
                conn_tasks.retain(|handle| !handle.is_finished());

                let idle_sleep = async {
                    match idle_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending::<()>().await,
                    }
                };

                tokio::select! {
                    biased;
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    _ = idle_sleep => {
                        if shared.authenticated_connections.load(Ordering::Acquire) == 0 {
                            tracing::info!("helper idle timeout reached; shutting down");
                            let _ = shared.shutdown_tx.send(true);
                            break;
                        }
                        idle_deadline = idle_timeout.map(|d| tokio::time::Instant::now() + d);
                    }
                    accepted = bound.listener().accept() => {
                        match accepted {
                            Ok((stream, _addr)) => {
                                let Ok(permit) = Arc::clone(&conn_semaphore).try_acquire_owned() else {
                                    tracing::warn!(
                                        max_connections = MAX_CONCURRENT_CONNECTIONS,
                                        "helper connection limit reached; rejecting peer"
                                    );
                                    drop(stream);
                                    continue;
                                };
                                let conn_shared = Arc::clone(&shared);
                                conn_tasks.push(tokio::spawn(async move {
                                    handle_connection(stream, conn_shared, permit).await;
                                }));
                            }
                            Err(err) => {
                                tracing::warn!("helper UDS accept error: {err}");
                                if *shutdown_rx.borrow() {
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            shared.safety.stop();
            shared.driver.stop_stream_sync();
            drop(bound);

            drain_or_abort_connections(conn_tasks).await;
            safety_forwarder.abort();
            if let Some(watcher) = parent_watcher {
                watcher.abort();
            }
        });

        Ok(HelperServerHandle {
            socket_path,
            shutdown_tx,
            join_handle,
        })
    }
}

async fn drain_or_abort_connections(mut conn_tasks: Vec<JoinHandle<()>>) {
    let deadline = tokio::time::Instant::now() + SHUTDOWN_DRAIN_TIMEOUT;
    for task in &mut conn_tasks {
        if task.is_finished() {
            continue;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() || tokio::time::timeout(remaining, &mut *task).await.is_err() {
            task.abort();
        }
    }
}

fn spawn_safety_forwarder(
    shared: &Arc<SharedState>,
    shutdown_tx: &watch::Sender<bool>,
) -> JoinHandle<()> {
    let mut safety_rx = shared.safety.subscribe();
    let safety_events_tx = shared.events_tx.clone();
    let mut safety_shutdown_rx = shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                _ = safety_shutdown_rx.changed() => {
                    if *safety_shutdown_rx.borrow() {
                        break;
                    }
                }
                recv = safety_rx.recv() => {
                    match recv {
                        Ok(event) => {
                            let _ = safety_events_tx.send(event);
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    })
}

fn spawn_parent_watcher(
    parent_pid: u32,
    poll_interval: Duration,
    shutdown_tx: watch::Sender<bool>,
) -> JoinHandle<()> {
    let poll = poll_interval.max(Duration::from_millis(50));
    let mut shutdown_rx = shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(poll);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    if !is_parent_alive(parent_pid) {
                        tracing::info!(parent_pid, "parent process exited; shutting down helper");
                        let _ = shutdown_tx.send(true);
                        break;
                    }
                }
            }
        }
    })
}

async fn handle_connection(
    stream: UnixStream,
    shared: Arc<SharedState>,
    _permit: OwnedSemaphorePermit,
) {
    if let Err(err) = verify_peer_same_uid(&stream) {
        tracing::warn!("rejected helper connection: {err}");
        return;
    }

    let (read_half, mut write_half) = stream.into_split();
    let (urgent_tx, mut urgent_rx) = mpsc::channel::<HelperResponseEnvelope>(32);
    let (out_tx, mut out_rx) = mpsc::channel::<HelperResponseEnvelope>(CLIENT_OUTBOUND_QUEUE);
    let max_frame_bytes = shared.max_frame_bytes;
    let mut writer_shutdown_rx = shared.shutdown_tx.subscribe();

    let writer_task = tokio::spawn(async move {
        let mut out_closed = false;
        loop {
            let next = tokio::select! {
                biased;
                _ = writer_shutdown_rx.changed() => {
                    if *writer_shutdown_rx.borrow() {
                        break;
                    }
                    continue;
                }
                msg = urgent_rx.recv() => match msg {
                    Some(env) => Some(env),
                    None => out_rx.try_recv().ok(),
                },
                msg = out_rx.recv(), if !out_closed => match msg {
                    Some(env) => Some(env),
                    None => {
                        out_closed = true;
                        continue;
                    }
                },
            };
            let Some(envelope) = next else {
                break;
            };
            let bytes = match encode_ndjson_line(&envelope, max_frame_bytes) {
                Ok(bytes) => bytes,
                Err(err) => {
                    tracing::error!("failed to encode helper response frame: {err}");
                    continue;
                }
            };
            let write_res = tokio::time::timeout(WRITE_FRAME_TIMEOUT, async {
                write_half.write_all(&bytes).await?;
                write_half.flush().await
            })
            .await;
            if !matches!(write_res, Ok(Ok(()))) {
                break;
            }
        }
        let _ = tokio::time::timeout(Duration::from_millis(250), write_half.shutdown()).await;
    });

    let mut reader = BufReader::new(read_half);
    let mut authenticated = false;
    let mut failed_auth_attempts = 0usize;
    let auth_deadline = tokio::time::Instant::now() + AUTH_HANDSHAKE_TIMEOUT;
    let mut event_forwarder: Option<JoinHandle<()>> = None;
    let mut rpc_tasks: Vec<JoinHandle<()>> = Vec::new();
    let rpc_semaphore = Arc::new(Semaphore::new(MAX_IN_FLIGHT_RPCS_PER_CONN));
    let mut shutdown_rx = shared.shutdown_tx.subscribe();
    let mut shutdown_requested = false;

    loop {
        let frame_limit = if authenticated {
            shared.max_frame_bytes
        } else {
            shared.max_frame_bytes.min(PRE_AUTH_MAX_FRAME_BYTES)
        };
        let auth_timeout = async {
            if authenticated {
                std::future::pending::<()>().await
            } else {
                tokio::time::sleep_until(auth_deadline).await
            }
        };

        let next_line = tokio::select! {
            biased;
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            _ = auth_timeout => {
                tracing::debug!("closing unauthenticated helper connection after handshake timeout");
                break;
            }
            line = read_bounded_line(&mut reader, frame_limit) => line,
        };

        let raw_line = match next_line {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(FrameReadError::FrameTooLarge { max_bytes }) => {
                let _ = send_bounded(
                    &out_tx,
                    HelperResponseEnvelope::Response {
                        id: 0,
                        result: HelperResult::err(
                            HelperErrorKind::InvalidInput,
                            format!("frame exceeded maximum size of {max_bytes} bytes"),
                        ),
                    },
                )
                .await;
                break;
            }
            Err(err) => {
                tracing::debug!("helper connection read error: {err}");
                break;
            }
        };

        if raw_line.trim().is_empty() {
            continue;
        }

        let envelope: HelperRequestEnvelope = match serde_json::from_str(&raw_line) {
            Ok(env) => env,
            Err(err) => {
                let _ = send_bounded(
                    &out_tx,
                    HelperResponseEnvelope::Response {
                        id: 0,
                        result: HelperResult::err(
                            HelperErrorKind::InvalidInput,
                            format!("malformed request JSON: {err}"),
                        ),
                    },
                )
                .await;
                if !authenticated {
                    failed_auth_attempts += 1;
                    if failed_auth_attempts >= MAX_FAILED_AUTH_ATTEMPTS {
                        break;
                    }
                }
                continue;
            }
        };

        if !authenticated {
            let (result, now_authed) = authenticate_hello(&envelope, &shared.auth_token);
            if !send_bounded(
                &out_tx,
                HelperResponseEnvelope::Response {
                    id: envelope.id,
                    result,
                },
            )
            .await
            {
                break;
            }
            if now_authed {
                authenticated = true;
                shared
                    .authenticated_connections
                    .fetch_add(1, Ordering::AcqRel);
                event_forwarder = Some(spawn_client_event_forwarder(
                    shared.events_tx.subscribe(),
                    out_tx.clone(),
                ));
            } else {
                failed_auth_attempts += 1;
                if failed_auth_attempts >= MAX_FAILED_AUTH_ATTEMPTS {
                    break;
                }
            }
            continue;
        }

        rpc_tasks.retain(|h| !h.is_finished());
        let is_shutdown = matches!(envelope.request, HelperRequest::Shutdown);
        let urgent = matches!(
            envelope.request,
            HelperRequest::Shutdown
                | HelperRequest::SafetyPanicStop
                | HelperRequest::SafetyStop
                | HelperRequest::SafetyStatus
                | HelperRequest::StreamStop
                | HelperRequest::Health
                | HelperRequest::Hello { .. }
        );
        if urgent {
            let result = dispatch_authenticated(&envelope, &shared).await;
            if is_shutdown {
                rpc_tasks.drain(..).for_each(|t| t.abort());
                if let Some(handle) = event_forwarder.take() {
                    handle.abort();
                }
            }
            if !send_reply(&urgent_tx, envelope.id, result).await {
                break;
            }
            if is_shutdown {
                shutdown_requested = true;
                break;
            }
            continue;
        }
        let Ok(rpc_permit) = Arc::clone(&rpc_semaphore).try_acquire_owned() else {
            let err =
                HelperResult::err(HelperErrorKind::Internal, "too many concurrent helper RPCs");
            if !send_reply(&urgent_tx, envelope.id, err).await {
                break;
            }
            continue;
        };
        let (task_shared, task_tx) = (Arc::clone(&shared), out_tx.clone());
        rpc_tasks.push(tokio::spawn(async move {
            let _rpc_permit = rpc_permit;
            let result = dispatch_authenticated(&envelope, &task_shared).await;
            let _ = send_reply(&task_tx, envelope.id, result).await;
        }));
    }

    rpc_tasks.drain(..).for_each(|t| t.abort());
    if let Some(handle) = event_forwarder {
        handle.abort();
    }
    drop(urgent_tx);
    drop(out_tx);
    let _ = tokio::time::timeout(SHUTDOWN_DRAIN_TIMEOUT, writer_task).await;
    if shutdown_requested {
        let _ = shared.shutdown_tx.send(true);
    }
    if authenticated {
        shared
            .authenticated_connections
            .fetch_sub(1, Ordering::AcqRel);
    }
}

async fn send_reply(
    tx: &mpsc::Sender<HelperResponseEnvelope>,
    id: u64,
    result: HelperResult,
) -> bool {
    send_bounded(tx, HelperResponseEnvelope::Response { id, result }).await
}

async fn send_bounded(
    out_tx: &mpsc::Sender<HelperResponseEnvelope>,
    envelope: HelperResponseEnvelope,
) -> bool {
    matches!(
        tokio::time::timeout(WRITE_FRAME_TIMEOUT, out_tx.send(envelope)).await,
        Ok(Ok(()))
    )
}

fn spawn_client_event_forwarder(
    mut rx: broadcast::Receiver<HelperEvent>,
    ev_tx: mpsc::Sender<HelperResponseEnvelope>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => match ev_tx.try_send(HelperResponseEnvelope::Event { event }) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        tracing::trace!(
                            "dropping lagged helper event for slow subscriber to preserve RPC replies"
                        );
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => break,
                },
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}
