//! Forward the initial voice status and live transcripts on the authenticated window stream.

use super::*;
use crate::routes::plugins::voice_frames;

pub(super) fn start(
    core: Arc<Core>,
    hub: Arc<Hub>,
    id: String,
    tx: mpsc::Sender<Out>,
    key: String,
) -> Result<JoinHandle<()>, CoreError> {
    let mut frames = Box::pin(voice_frames(&core)?);
    Ok(tokio::spawn(async move {
        while let Some((kind, payload)) = frames.next().await {
            let out = Out {
                topic: key.clone(),
                seq: None,
                body: Body::Event(json!({ "kind": kind, "event": payload })),
            };
            if !put(&hub, &id, &tx, out).await {
                return;
            }
        }
        put(&hub, &id, &tx, control(&key, "closed", Some("gone"))).await;
    }))
}
