//! Connection wire helpers for [`super::HelperServer`]: response frame encoding with
//! error fallback, bounded outbound sends, event forwarding, and authenticated connection tracking.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use orbyn_computer::{
    HelperErrorKind, HelperEvent, HelperResponseEnvelope, HelperResult, encode_ndjson_line,
};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::dispatch::SharedState;

pub(super) struct AuthConnectionGuard {
    shared: Arc<SharedState>,
    auth_conns_tx: watch::Sender<usize>,
}

impl AuthConnectionGuard {
    pub(super) fn enter(shared: Arc<SharedState>, auth_conns_tx: watch::Sender<usize>) -> Self {
        shared
            .authenticated_connections
            .fetch_add(1, Ordering::AcqRel);
        auth_conns_tx.send_modify(|n| *n += 1);
        Self {
            shared,
            auth_conns_tx,
        }
    }
}

impl Drop for AuthConnectionGuard {
    fn drop(&mut self) {
        self.shared
            .authenticated_connections
            .fetch_sub(1, Ordering::AcqRel);
        self.auth_conns_tx.send_modify(|n| *n = n.saturating_sub(1));
    }
}

pub(super) enum EncodedFrame {
    Bytes(Vec<u8>),
    SkipEvent,
    Fatal,
}

/// Encodes an outbound response or event envelope. If encoding a correlated RPC `Response`
/// fails (e.g. oversized screenshot), falls back to a small `Internal` error `Response` with
/// the same request `id` so the caller fails fast instead of hanging forever.
pub(super) fn encode_response_or_fallback(
    envelope: HelperResponseEnvelope,
    max_frame_bytes: usize,
) -> EncodedFrame {
    match encode_ndjson_line(&envelope, max_frame_bytes) {
        Ok(bytes) => EncodedFrame::Bytes(bytes),
        Err(err) => {
            tracing::error!("failed to encode helper response frame: {err}");
            let HelperResponseEnvelope::Response { id, .. } = envelope else {
                return EncodedFrame::SkipEvent;
            };
            let fallback = HelperResponseEnvelope::Response {
                id,
                result: HelperResult::err(
                    HelperErrorKind::Internal,
                    format!("response frame could not be encoded: {err}"),
                ),
            };
            match encode_ndjson_line(&fallback, max_frame_bytes) {
                Ok(bytes) => EncodedFrame::Bytes(bytes),
                Err(fallback_err) => {
                    let minimal = HelperResponseEnvelope::Response {
                        id,
                        result: HelperResult::err(HelperErrorKind::Internal, "response too large"),
                    };
                    match encode_ndjson_line(&minimal, max_frame_bytes) {
                        Ok(bytes) => EncodedFrame::Bytes(bytes),
                        Err(min_err) => {
                            tracing::error!(
                                id,
                                %fallback_err,
                                %min_err,
                                "failed to encode fallback helper error response; closing connection"
                            );
                            EncodedFrame::Fatal
                        }
                    }
                }
            }
        }
    }
}

pub(super) async fn send_reply(
    tx: &mpsc::Sender<HelperResponseEnvelope>,
    id: u64,
    result: HelperResult,
    timeout: Duration,
) -> bool {
    send_bounded(tx, HelperResponseEnvelope::Response { id, result }, timeout).await
}

pub(super) async fn send_bounded(
    out_tx: &mpsc::Sender<HelperResponseEnvelope>,
    envelope: HelperResponseEnvelope,
    timeout: Duration,
) -> bool {
    matches!(
        tokio::time::timeout(timeout, out_tx.send(envelope)).await,
        Ok(Ok(()))
    )
}

pub(super) fn spawn_client_event_forwarder(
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
