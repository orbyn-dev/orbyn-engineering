//! Frame-writing helpers for the Claude CLI stream-json protocol.

use serde_json::json;
use tokio::io::{AsyncWrite, AsyncWriteExt};

const INTERRUPT_ID: &str = "orbyn-interrupt";

pub(super) async fn write_frame<W: AsyncWrite + Unpin>(
    stdin: &mut W,
    frame: &str,
    action: &str,
) -> std::io::Result<()> {
    let result = async {
        stdin.write_all(frame.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await
    }
    .await;
    if let Err(error) = &result {
        tracing::debug!(%error, "could not {action}");
    }
    result
}

pub(super) fn interrupt_request() -> String {
    json!({
        "type": "control_request",
        "request_id": INTERRUPT_ID,
        "request": { "subtype": "interrupt" },
    })
    .to_string()
}
