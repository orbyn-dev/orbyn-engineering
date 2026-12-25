use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;

use serde_json::json;
use tokio::sync::{broadcast, mpsc};

use super::{Incoming, Shared, dispatch, lock};

#[test]
fn orphan_background_started_without_route_or_deferred_is_not_inserted() {
    let shared = Shared {
        next_id: AtomicU64::new(2),
        pending: Mutex::default(),
        book: Mutex::default(),
        malformed: AtomicU64::new(0),
        can_stop_task: false,
        can_background_hold: false,
        auth_tx: broadcast::channel(8).0,
    };
    let (outbox, _rx) = mpsc::unbounded_channel();
    dispatch(
        &shared,
        Incoming::Background {
            session_id: "sess-orphan".into(),
            event: json!({
                "type": "started",
                "id": "bg-orphan-1",
                "kind": "shell",
                "command": "sleep 1"
            }),
        },
        &mut HashSet::new(),
        &outbox,
    );
    assert!(
        lock(&shared.book).background.is_empty(),
        "background task for an unrouted/non-deferred session must not be stored as an orphan"
    );
}
