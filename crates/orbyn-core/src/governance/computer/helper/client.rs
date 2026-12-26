//! Authenticated NDJSON Unix domain socket RPC client for `orbyn-computer-use`.

#![cfg(unix)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_computer::{
    ComputerError, FrameReadError, HELPER_PROTOCOL_VERSION, HelperEvent, HelperPayload,
    HelperRequest, HelperRequestEnvelope, HelperResponseEnvelope, HelperResult,
    MAX_HELPER_FRAME_BYTES, encode_ndjson_line, read_bounded_line,
};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Mutex as AsyncMutex, broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

type RpcResult<T> = Result<T, ComputerError>;
type PendingMap = HashMap<u64, oneshot::Sender<RpcResult<HelperPayload>>>;

/// Removes an unpaid pending RPC entry if the awaiting future is dropped or times out.
struct PendingEntryGuard<'a> {
    pending: &'a Arc<Mutex<PendingMap>>,
    id: u64,
    armed: bool,
}

impl Drop for PendingEntryGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            lock(self.pending).remove(&self.id);
        }
    }
}

/// Disconnects the socket if a frame write is cancelled mid-flight, preventing truncated NDJSON
/// lines from poisoning subsequent RPCs on the stream.
struct WriteGuard<'a> {
    client: &'a HelperClient,
    armed: bool,
}

impl Drop for WriteGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.client
                .disconnect("helper IPC write cancelled mid-frame");
        }
    }
}

/// Authenticated async RPC + live event client connected to an `orbyn-computer-use` UDS server.
pub struct HelperClient {
    writer: AsyncMutex<OwnedWriteHalf>,
    pending: Arc<Mutex<PendingMap>>,
    next_id: AtomicU64,
    connected: Arc<AtomicBool>,
    events_tx: broadcast::Sender<HelperEvent>,
    helper_pid: u32,
    reader_task: Mutex<Option<JoinHandle<()>>>,
}

impl HelperClient {
    pub async fn connect(path: impl AsRef<Path>, token: impl Into<String>) -> RpcResult<Self> {
        Self::connect_with_timeout(path, token, HANDSHAKE_TIMEOUT).await
    }

    pub async fn connect_with_timeout(
        path: impl AsRef<Path>,
        token: impl Into<String>,
        handshake_timeout: Duration,
    ) -> RpcResult<Self> {
        let path = path.as_ref();
        let deadline = tokio::time::Instant::now() + handshake_timeout;
        let stream = timeout(handshake_timeout, UnixStream::connect(path))
            .await
            .map_err(|_| plat(format!("timed out connecting to {}", path.display())))?
            .map_err(|e| plat(format!("connect {}: {e}", path.display())))?;

        Self::handshake(stream, token, deadline).await
    }

    async fn handshake(
        stream: UnixStream,
        token: impl Into<String>,
        deadline: tokio::time::Instant,
    ) -> RpcResult<Self> {
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let helper_pid =
            perform_hello(&mut reader, &mut write_half, token.into(), remaining).await?;

        let pending = Arc::new(Mutex::new(HashMap::new()));
        let connected = Arc::new(AtomicBool::new(true));
        let (events_tx, _) = broadcast::channel(256);
        let task = spawn_reader(
            reader,
            pending.clone(),
            connected.clone(),
            events_tx.clone(),
        );
        Ok(Self {
            writer: AsyncMutex::new(write_half),
            pending,
            next_id: AtomicU64::new(2),
            connected,
            events_tx,
            helper_pid,
            reader_task: Mutex::new(Some(task)),
        })
    }

    pub fn helper_pid(&self) -> u32 {
        self.helper_pid
    }
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }
    pub fn subscribe_events(&self) -> broadcast::Receiver<HelperEvent> {
        self.events_tx.subscribe()
    }

    #[cfg(test)]
    pub(super) fn pending_len(&self) -> usize {
        lock(&self.pending).len()
    }

    pub async fn request(&self, req: HelperRequest) -> RpcResult<HelperPayload> {
        self.request_with_timeout(req, REQUEST_TIMEOUT).await
    }

    pub async fn request_with_timeout(
        &self,
        req: HelperRequest,
        req_timeout: Duration,
    ) -> RpcResult<HelperPayload> {
        if !self.is_connected() {
            return Err(plat("helper IPC connection is closed"));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let frame =
            encode_ndjson_line(&HelperRequestEnvelope::new(id, req), MAX_HELPER_FRAME_BYTES)
                .map_err(|e| ComputerError::InvalidInput(format!("encode helper request: {e}")))?;

        let (tx, rx) = oneshot::channel();
        {
            let mut g = lock(&self.pending);
            if !self.is_connected() {
                return Err(plat("helper IPC connection is closed"));
            }
            g.insert(id, tx);
        }
        let mut pending_guard = PendingEntryGuard {
            pending: &self.pending,
            id,
            armed: true,
        };

        {
            let mut w = self.writer.lock().await;
            if !self.is_connected() {
                return Err(plat("helper IPC connection is closed"));
            }
            let mut write_guard = WriteGuard {
                client: self,
                armed: true,
            };
            let res = timeout(WRITE_TIMEOUT, async {
                w.write_all(&frame).await?;
                w.flush().await
            })
            .await;
            write_guard.armed = false;
            if !matches!(res, Ok(Ok(()))) {
                let msg = match res {
                    Ok(Err(e)) => format!("helper write failed: {e}"),
                    _ => "timed out writing helper request".into(),
                };
                self.disconnect(&msg);
                return Err(plat(msg));
            }
        }

        match timeout(req_timeout, rx).await {
            Ok(Ok(res)) => {
                pending_guard.armed = false;
                res
            }
            Ok(Err(_)) => {
                pending_guard.armed = false;
                Err(plat("helper closed before response arrived"))
            }
            Err(_) => Err(plat(format!("helper RPC {id} timed out"))),
        }
    }

    pub async fn shutdown(&self) -> RpcResult<()> {
        let res = if self.is_connected() {
            self.request_with_timeout(HelperRequest::Shutdown, SHUTDOWN_TIMEOUT)
                .await
                .map(|_| ())
        } else {
            Ok(())
        };
        self.disconnect("helper client shut down");
        let _ = timeout(
            Duration::from_millis(250),
            self.writer.lock().await.shutdown(),
        )
        .await;
        if let Some(h) = lock(&self.reader_task).take() {
            h.abort();
        }
        res
    }

    fn disconnect(&self, reason: &str) {
        self.connected.store(false, Ordering::Release);
        for (_, tx) in lock(&self.pending).drain() {
            let _ = tx.send(Err(plat(reason)));
        }
    }
}

impl Drop for HelperClient {
    fn drop(&mut self) {
        self.connected.store(false, Ordering::Release);
        if let Some(h) = lock(&self.reader_task).take() {
            h.abort();
        }
    }
}

async fn perform_hello(
    reader: &mut BufReader<OwnedReadHalf>,
    writer: &mut OwnedWriteHalf,
    token: String,
    hello_timeout: Duration,
) -> RpcResult<u32> {
    let req = HelperRequest::Hello {
        protocol_version: HELPER_PROTOCOL_VERSION,
        token,
    };
    let frame = encode_ndjson_line(&HelperRequestEnvelope::new(1, req), MAX_HELPER_FRAME_BYTES)
        .map_err(|e| ComputerError::InvalidInput(format!("encode hello: {e}")))?;
    timeout(hello_timeout, async {
        writer
            .write_all(&frame)
            .await
            .map_err(|e| plat(format!("send hello: {e}")))?;
        writer
            .flush()
            .await
            .map_err(|e| plat(format!("flush hello: {e}")))?;
        let raw = read_bounded_line(reader, MAX_HELPER_FRAME_BYTES)
            .await
            .map_err(|e| plat(format!("read hello: {e}")))?
            .ok_or_else(|| plat("helper closed during hello"))?;
        let env: HelperResponseEnvelope =
            serde_json::from_str(&raw).map_err(|e| plat(format!("invalid hello JSON: {e}")))?;
        match env {
            HelperResponseEnvelope::Response { id: 1, result } => match map_result(result)? {
                HelperPayload::Hello {
                    protocol_version: HELPER_PROTOCOL_VERSION,
                    helper_pid,
                } => Ok(helper_pid),
                other => Err(plat(format!("unexpected hello payload: {other:?}"))),
            },
            other => Err(plat(format!("unexpected hello envelope: {other:?}"))),
        }
    })
    .await
    .map_err(|_| plat("helper hello handshake timed out"))?
}

fn spawn_reader(
    mut reader: BufReader<OwnedReadHalf>,
    pending: Arc<Mutex<PendingMap>>,
    connected: Arc<AtomicBool>,
    events_tx: broadcast::Sender<HelperEvent>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let reason = loop {
            match read_bounded_line(&mut reader, MAX_HELPER_FRAME_BYTES).await {
                Ok(Some(line)) if line.trim().is_empty() => continue,
                Ok(Some(line)) => match serde_json::from_str::<HelperResponseEnvelope>(&line) {
                    Ok(HelperResponseEnvelope::Response { id, result }) => {
                        if let Some(tx) = lock(&pending).remove(&id) {
                            let _ = tx.send(map_result(result));
                        }
                    }
                    Ok(HelperResponseEnvelope::Event { event }) => {
                        let _ = events_tx.send(event);
                    }
                    Err(e) => tracing::warn!("ignoring malformed helper IPC frame: {e}"),
                },
                Ok(None) => break "helper IPC closed by peer".into(),
                Err(FrameReadError::FrameTooLarge { max_bytes }) => {
                    break format!("helper frame exceeded {max_bytes} bytes");
                }
                Err(e) => break format!("helper IPC read error: {e}"),
            }
        };
        connected.store(false, Ordering::Release);
        for (_, tx) in lock(&pending).drain() {
            let _ = tx.send(Err(plat(&reason)));
        }
    })
}

fn map_result(r: HelperResult) -> RpcResult<HelperPayload> {
    match r {
        HelperResult::Ok { payload } => Ok(payload),
        HelperResult::Err {
            kind,
            message,
            detail,
        } => Err(HelperResult::into_computer_error(kind, message, detail)),
    }
}

fn plat(msg: impl Into<String>) -> ComputerError {
    ComputerError::PlatformError(msg.into())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn write_error_drains_pending_rpcs_with_write_failure_reason() {
        // No socket pathname, even when the host has a long temporary directory.
        let (client_stream, stream) = UnixStream::pair().unwrap();
        let (received_tx, received_rx) = oneshot::channel::<()>();
        let (keep_alive_tx, keep_alive_rx) = oneshot::channel::<()>();

        let server = tokio::spawn(async move {
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);

            let hello_line = read_bounded_line(&mut reader, MAX_HELPER_FRAME_BYTES)
                .await
                .unwrap()
                .unwrap();
            let hello: HelperRequestEnvelope = serde_json::from_str(&hello_line).unwrap();
            let resp = HelperResponseEnvelope::Response {
                id: hello.id,
                result: HelperResult::Ok {
                    payload: HelperPayload::Hello {
                        protocol_version: HELPER_PROTOCOL_VERSION,
                        helper_pid: std::process::id(),
                    },
                },
            };
            let encoded = encode_ndjson_line(&resp, MAX_HELPER_FRAME_BYTES).unwrap();
            write_half.write_all(&encoded).await.unwrap();
            write_half.flush().await.unwrap();

            // Read the first RPC request without replying so it stays in `client.pending`.
            let _first = read_bounded_line(&mut reader, MAX_HELPER_FRAME_BYTES)
                .await
                .unwrap()
                .unwrap();

            let _ = received_tx.send(());
            let _ = keep_alive_rx.await;
        });

        let deadline = tokio::time::Instant::now() + HANDSHAKE_TIMEOUT;
        let client = Arc::new(
            HelperClient::handshake(client_stream, "tok", deadline)
                .await
                .unwrap(),
        );
        let pending_client = Arc::clone(&client);
        let pending_call = tokio::spawn(async move {
            pending_client
                .request_with_timeout(HelperRequest::Health, Duration::from_secs(5))
                .await
        });

        timeout(Duration::from_secs(5), received_rx)
            .await
            .expect("server must receive the first request")
            .unwrap();

        // Queue two writers behind `client.writer` while `connected == true` so both pass
        // the outer `is_connected()` checks and contend directly on `self.writer.lock().await`.
        let mut hold = client.writer.lock().await;
        // Peer read shutdown need not fail the next write on every Unix host.
        // Shut down our write half while the server keeps the response stream open.
        hold.shutdown().await.unwrap();
        let c1 = Arc::clone(&client);
        let c2 = Arc::clone(&client);
        let w1 = tokio::spawn(async move {
            c1.request_with_timeout(HelperRequest::Health, Duration::from_secs(5))
                .await
        });
        let w2 = tokio::spawn(async move {
            c2.request_with_timeout(HelperRequest::Health, Duration::from_secs(5))
                .await
        });
        timeout(Duration::from_secs(5), async {
            while client.pending_len() < 3 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("both writers must queue behind the lock");
        drop(hold);

        let r1 = w1.await.unwrap().expect_err("first writer must fail");
        let r2 = w2.await.unwrap().expect_err("second writer must fail");
        let msgs = [r1.to_string(), r2.to_string()];
        assert!(
            msgs.iter().any(|m| m.contains("helper write failed:")),
            "one writer must report the BrokenPipe write failure: {msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("helper IPC connection is closed")),
            "the queued writer must see disconnect under the writer lock instead of writing again: {msgs:?}"
        );

        let pending_err = pending_call
            .await
            .unwrap()
            .expect_err("pending RPC must fail when write disconnects");
        let reason = pending_err.to_string();
        assert!(
            reason.contains("helper write failed:"),
            "pending RPC must see write failure reason, not cancel reason: {reason}"
        );
        assert!(
            !reason.contains("cancelled mid-frame"),
            "WriteGuard must not clobber write error reason: {reason}"
        );

        let _ = keep_alive_tx.send(());
        server.await.unwrap();
    }
}
