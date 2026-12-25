//! Feeds one account approval topic from an `AccountCenter` stream.

use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use tokio::sync::mpsc;

use super::{Out, control, event, put};
use crate::http::mux::Hub;

/// Sends each value and ends the topic when a look fails, so the window falls back to polling.
pub(super) async fn follow<T: serde::Serialize + Send + 'static>(
    hub: Arc<Hub>,
    id: String,
    tx: mpsc::Sender<Out>,
    key: String,
    mut frames: impl Stream<Item = orbyn_core::Result<T>> + Unpin,
) {
    while let Some(next) = frames.next().await {
        match next {
            Ok(value) => {
                let Some(out) = event(&key, None, &value) else {
                    continue;
                };
                if !put(&hub, &id, &tx, out).await {
                    return;
                }
            }
            Err(_) => {
                put(&hub, &id, &tx, control(&key, "closed", Some("unavailable"))).await;
                return;
            }
        }
    }
}
