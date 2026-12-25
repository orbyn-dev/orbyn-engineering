use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use orbyn_contracts::{WorkerPointerEvent, WorkerPreviewFrame};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;

type HubKey = (usize, String, String, u8);

struct HubEntry {
    id: u64,
    viewers: usize,
    tx: broadcast::Sender<Arc<str>>,
    cancel: CancellationToken,
}

#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum WorkerMsg<'a> {
    Frame { frame: &'a WorkerPreviewFrame },
    Pointer { pointer: &'a WorkerPointerEvent },
}

fn encode_json<T: serde::Serialize>(value: &T) -> Option<Arc<str>> {
    serde_json::to_string(value).ok().map(Arc::<str>::from)
}

fn forward<T: serde::Serialize>(tx: &broadcast::Sender<Arc<str>>, value: &T) {
    if let Some(msg) = encode_json(value) {
        let _ = tx.send(msg);
    }
}

/// Decrements the hub's explicit viewer count on drop; cancels the relay and removes the
/// entry once the last viewer disconnects, regardless of drop order relative to `rx`.
pub(super) struct ViewerGuard {
    hub: Arc<PreviewBroadcastHub>,
    key: HubKey,
    id: u64,
}

impl Drop for ViewerGuard {
    fn drop(&mut self) {
        let mut map = self.hub.lock();
        let remove = if let Some(entry) = map.get_mut(&self.key)
            && entry.id == self.id
        {
            entry.viewers = entry.viewers.saturating_sub(1);
            entry.viewers == 0
        } else {
            false
        };
        if remove && let Some(removed) = map.remove(&self.key) {
            removed.cancel.cancel();
        }
    }
}

/// Per-tab hub that pre-serializes pointer and worker preview payloads ONCE per broadcast
/// into `Arc<str>` instead of re-serializing per connected viewer.
#[derive(Default)]
pub(super) struct PreviewBroadcastHub {
    entries: Mutex<HashMap<HubKey, HubEntry>>,
    next_id: AtomicU64,
}

impl PreviewBroadcastHub {
    pub(super) fn global() -> &'static Arc<Self> {
        static HUB: OnceLock<Arc<PreviewBroadcastHub>> = OnceLock::new();
        HUB.get_or_init(|| Arc::new(Self::default()))
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<HubKey, HubEntry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn subscribe_or_spawn<F, Fut>(
        self: &Arc<Self>,
        key: HubKey,
        capacity: usize,
        make_relay: F,
    ) -> (broadcast::Receiver<Arc<str>>, ViewerGuard)
    where
        F: FnOnce(broadcast::Sender<Arc<str>>, CancellationToken) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mut map = self.lock();
        let (rx, id) = if let Some(entry) = map.get_mut(&key)
            && entry.viewers > 0
        {
            entry.viewers += 1;
            (entry.tx.subscribe(), entry.id)
        } else {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
            let (tx, rx) = broadcast::channel(capacity);
            let cancel = CancellationToken::new();
            if let Some(old) = map.insert(
                key.clone(),
                HubEntry {
                    id,
                    viewers: 1,
                    tx: tx.clone(),
                    cancel: cancel.clone(),
                },
            ) {
                old.cancel.cancel();
            }
            drop(map);
            let (hub, rkey, fut) = (Arc::clone(self), key.clone(), make_relay(tx, cancel));
            tokio::spawn(async move {
                fut.await;
                let mut map = hub.lock();
                if map.get(&rkey).is_some_and(|cur| cur.id == id) {
                    map.remove(&rkey);
                }
            });
            (rx, id)
        };
        let guard = ViewerGuard {
            hub: Arc::clone(self),
            key,
            id,
        };
        (rx, guard)
    }

    pub(super) fn subscribe_pointers(
        self: &Arc<Self>,
        core: &Arc<orbyn_core::Core>,
        thread_id: &str,
        tab_id: &str,
    ) -> Result<(broadcast::Receiver<Arc<str>>, ViewerGuard), orbyn_core::CoreError> {
        let mut upstream = core.previews.subscribe_pointers(thread_id, tab_id)?;
        let key = hub_key(core, thread_id, tab_id, 0);
        Ok(self.subscribe_or_spawn(key, 16, |tx, cancel| async move {
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    ev = upstream.recv() => match ev {
                        Ok(e) => forward(&tx, &e),
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => break,
                    },
                }
            }
        }))
    }

    pub(super) fn subscribe_worker_stream(
        self: &Arc<Self>,
        core: &Arc<orbyn_core::Core>,
        thread_id: &str,
        tab_id: &str,
    ) -> Result<(broadcast::Receiver<Arc<str>>, ViewerGuard), orbyn_core::CoreError> {
        // Subscribe upstream first to validate tab ownership and arm `initial_frame_pending`.
        let frames = core.previews.subscribe_worker_frames(thread_id, tab_id)?;
        let pointers = core.previews.subscribe_worker_pointers(thread_id, tab_id)?;
        let key = hub_key(core, thread_id, tab_id, 1);
        Ok(self.subscribe_or_spawn(key, 32, |tx, cancel| {
            worker_relay(frames, pointers, tx, cancel)
        }))
    }
}

fn hub_key(core: &Arc<orbyn_core::Core>, tid: &str, tab: &str, kind: u8) -> HubKey {
    let ptr = Arc::as_ptr(core) as usize;
    (ptr, tid.into(), tab.into(), kind)
}

async fn worker_relay(
    mut frames: broadcast::Receiver<WorkerPreviewFrame>,
    mut pointers: broadcast::Receiver<WorkerPointerEvent>,
    tx: broadcast::Sender<Arc<str>>,
    cancel: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            f = frames.recv() => match f {
                Ok(ref frame) => forward(&tx, &WorkerMsg::Frame { frame }),
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            },
            p = pointers.recv() => match p {
                Ok(ref pointer) => forward(&tx, &WorkerMsg::Pointer { pointer }),
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            },
        }
    }
}

#[cfg(test)]
mod devices {
    mod preview {
        use super::super::*;
        use orbyn_contracts::PreviewPointer;

        const FRAME_JSON: &str = r#"{"meta":{"workspace_id":"ws-1","generation":2,"surface_id":"tab-1","viewport_epoch":5,"sequence":11,"captured_at_ms":1700000000000,"width":1280,"height":720,"scroll_x":0.0,"scroll_y":42.0,"scale":2.0,"redacted":false},"jpeg_base64":"AAAA"}"#;
        const WPTR_JSON: &str = r#"{"workspace_id":"ws-1","generation":2,"surface_id":"tab-1","viewport_epoch":5,"sequence":12,"captured_at_ms":1700000000100,"x":64.0,"y":96.0,"width":1280,"height":720,"scale":2.0,"worker_id":"builder","worker_name":"Builder","kind":"action_marker","phase":"click","acknowledged":true,"action_label":"click submit"}"#;

        #[test]
        fn wire_format_parity_for_pointers_and_worker_stream() {
            let ptr: PreviewPointer = serde_json::from_str(
                r#"{"sequence":7,"phase":"click","x":120.5,"y":88.25,"width":1280,"height":720}"#,
            )
            .unwrap();
            let got = encode_json(&ptr).unwrap();
            assert_eq!(got.as_ref(), serde_json::to_string(&ptr).unwrap());
            let frame: WorkerPreviewFrame = serde_json::from_str(FRAME_JSON).unwrap();
            let raw = encode_json(&WorkerMsg::Frame { frame: &frame }).unwrap();
            let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(val, serde_json::json!({ "type": "frame", "frame": frame }));
            let wptr: WorkerPointerEvent = serde_json::from_str(WPTR_JSON).unwrap();
            let raw = encode_json(&WorkerMsg::Pointer { pointer: &wptr }).unwrap();
            let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(
                val,
                serde_json::json!({ "type": "pointer", "pointer": wptr })
            );
        }

        #[tokio::test]
        async fn hub_shares_preserialized_arc_across_viewers_and_cleans_up() {
            let hub = Arc::new(PreviewBroadcastHub::default());
            let (frame_tx, frame_rx) = broadcast::channel::<WorkerPreviewFrame>(16);
            let (ptr_tx, ptr_rx) = broadcast::channel::<WorkerPointerEvent>(16);
            let key = (1, "t1".into(), "tab1".into(), 1);
            let (mut v1, g1) = hub.subscribe_or_spawn(key.clone(), 32, |tx, cancel| {
                worker_relay(frame_rx, ptr_rx, tx, cancel)
            });
            let (mut v2, g2) = hub.subscribe_or_spawn(key, 32, |_, _| async {
                panic!("second viewer must reuse existing relay");
            });

            let frame: WorkerPreviewFrame = serde_json::from_str(FRAME_JSON).unwrap();
            frame_tx.send(frame.clone()).unwrap();
            let (f1, f2) = (v1.recv().await.unwrap(), v2.recv().await.unwrap());
            assert!(Arc::ptr_eq(&f1, &f2));
            let wptr: WorkerPointerEvent = serde_json::from_str(WPTR_JSON).unwrap();
            ptr_tx.send(wptr.clone()).unwrap();
            let (p1, p2) = (v1.recv().await.unwrap(), v2.recv().await.unwrap());
            assert!(Arc::ptr_eq(&p1, &p2));

            drop((v1, g1));
            assert_eq!(hub.lock().len(), 1);
            drop((v2, g2));
            assert_eq!(hub.lock().len(), 0);
        }

        #[tokio::test]
        async fn guard_drop_before_rx_and_disconnect_race_keep_viewer2_alive() {
            let hub = Arc::new(PreviewBroadcastHub::default());
            let (frame_tx, frame_rx) = broadcast::channel::<WorkerPreviewFrame>(16);
            let (_ptr_tx, ptr_rx) = broadcast::channel::<WorkerPointerEvent>(16);
            let key = (1, "t1".into(), "tab-drop".into(), 1);
            let (mut rx, guard) = hub.subscribe_or_spawn(key, 32, |tx, cancel| {
                worker_relay(frame_rx, ptr_rx, tx, cancel)
            });
            // Dropping ViewerGuard BEFORE rx must still remove the entry and stop the relay.
            drop(guard);
            assert_eq!(hub.lock().len(), 0);
            assert_eq!(rx.recv().await, Err(RecvError::Closed));
            drop(frame_tx);

            // Simulate viewer 1 dropping `rx` before viewer 2 subscribes, while a frame arrives
            // during the 0-receiver window and viewer 1's guard drops afterwards.
            let (frame_tx, frame_rx) = broadcast::channel::<WorkerPreviewFrame>(16);
            let (_ptr_tx, ptr_rx) = broadcast::channel::<WorkerPointerEvent>(16);
            let key2 = (1, "t1".into(), "tab-race".into(), 1);
            let (v1, g1) = hub.subscribe_or_spawn(key2.clone(), 32, |tx, cancel| {
                worker_relay(frame_rx, ptr_rx, tx, cancel)
            });
            drop(v1);
            let frame: WorkerPreviewFrame = serde_json::from_str(FRAME_JSON).unwrap();
            frame_tx.send(frame.clone()).unwrap();
            tokio::task::yield_now().await;

            let (mut v2, g2) = hub.subscribe_or_spawn(key2, 32, |_, _| async {
                panic!("relay must stay alive for viewer 2 during transient 0-receiver window");
            });
            drop(g1);
            assert_eq!(hub.lock().len(), 1);

            frame_tx.send(frame).unwrap();
            assert!(v2.recv().await.is_ok());
            drop((v2, g2));
            assert_eq!(hub.lock().len(), 0);
        }
    }
}
