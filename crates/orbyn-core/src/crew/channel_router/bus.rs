use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use orbyn_contracts::ThreadChannelEvent;
use tokio::sync::broadcast;

use super::state::CHANNEL_BROADCAST_CAPACITY;

const INITIAL_SWEEP_THRESHOLD: usize = 64;

struct ShardState {
    map: HashMap<String, broadcast::Sender<ThreadChannelEvent>>,
    next_sweep: usize,
}

/// Thread-sharded `ThreadChannelEvent` broadcast bus: isolated per-thread ring buffers plus
/// a wildcard stream (`subscribe_all`) for global callers.
pub(super) struct ThreadEventBus {
    global: broadcast::Sender<ThreadChannelEvent>,
    shards: Mutex<ShardState>,
}

impl ThreadEventBus {
    pub(super) fn new() -> Self {
        Self {
            global: broadcast::channel(CHANNEL_BROADCAST_CAPACITY).0,
            shards: Mutex::new(ShardState {
                map: HashMap::new(),
                next_sweep: INITIAL_SWEEP_THRESHOLD,
            }),
        }
    }

    fn lock_shards(&self) -> MutexGuard<'_, ShardState> {
        self.shards.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn subscribe_all(&self) -> broadcast::Receiver<ThreadChannelEvent> {
        self.global.subscribe()
    }

    pub(super) fn subscribe_thread(
        &self,
        thread_id: &str,
    ) -> broadcast::Receiver<ThreadChannelEvent> {
        let mut state = self.lock_shards();
        if let Some(tx) = state.map.get(thread_id)
            && tx.receiver_count() > 0
        {
            return tx.subscribe();
        }
        if state.map.len() >= state.next_sweep {
            state.map.retain(|_, tx| tx.receiver_count() > 0);
            state.next_sweep = state
                .map
                .len()
                .saturating_mul(2)
                .max(INITIAL_SWEEP_THRESHOLD);
        }
        let (tx, rx) = broadcast::channel(CHANNEL_BROADCAST_CAPACITY);
        state.map.insert(thread_id.to_owned(), tx);
        rx
    }

    pub(super) fn send(&self, event: ThreadChannelEvent) {
        let has_global = self.global.receiver_count() > 0;
        let mut state = self.lock_shards();
        if let Some(tx) = state.map.get(&event.thread_id) {
            if tx.receiver_count() > 0 {
                if has_global {
                    let _ = tx.send(event.clone());
                } else {
                    let _ = tx.send(event);
                    return;
                }
            } else {
                state.map.remove(&event.thread_id);
            }
        }
        drop(state);
        if has_global {
            let _ = self.global.send(event);
        }
    }

    pub(super) fn cleanup_thread(&self, thread_id: &str) {
        let mut state = self.lock_shards();
        if state
            .map
            .get(thread_id)
            .is_some_and(|tx| tx.receiver_count() == 0)
        {
            state.map.remove(thread_id);
        }
    }

    #[cfg(test)]
    pub(super) fn shard_count(&self) -> usize {
        self.lock_shards().map.len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_contracts::ThreadChannelState;
    use tokio::sync::broadcast::error::TryRecvError;

    use super::*;
    use crate::crew::bot_drain::BotDrainScheduler;
    use crate::crew::channel_router::ThreadChannelService;

    #[test]
    fn thread_a_burst_never_lags_thread_b() {
        let svc = ThreadChannelService::new(Arc::new(BotDrainScheduler::new()));
        let (mut rx_a, mut rx_b, mut rx_all) = (
            svc.subscribe_thread("a"),
            svc.subscribe_thread("b"),
            svc.subscribe(),
        );
        svc.emit("b", ThreadChannelState::Routing, Vec::new());
        for _ in 0..(CHANNEL_BROADCAST_CAPACITY * 2 + 32) {
            svc.emit("a", ThreadChannelState::Dispatched, Vec::new());
        }
        svc.emit("b", ThreadChannelState::Idle, Vec::new());

        let (e1, e2) = (rx_b.try_recv().unwrap(), rx_b.try_recv().unwrap());
        assert_eq!((e1.thread_id.as_str(), e1.seq), ("b", Some(1)));
        assert_eq!((e2.thread_id.as_str(), e2.seq), ("b", Some(2)));
        assert_eq!(rx_b.try_recv(), Err(TryRecvError::Empty));
        assert!(matches!(rx_a.try_recv(), Err(TryRecvError::Lagged(_))));
        assert!(matches!(rx_all.try_recv(), Err(TryRecvError::Lagged(_))));
        while !matches!(rx_all.try_recv(), Err(TryRecvError::Empty)) {}
        svc.emit("c", ThreadChannelState::Routing, Vec::new());
        assert_eq!(rx_all.try_recv().unwrap().thread_id, "c");
    }

    #[test]
    fn unsubscribed_shards_are_cleaned_up_and_watermark_scales_with_live_threads() {
        let svc = ThreadChannelService::new(Arc::new(BotDrainScheduler::new()));
        let rx = svc.subscribe_thread("ephemeral-1");
        assert_eq!(svc.bus_shard_count(), 1);
        drop(rx);
        svc.emit("ephemeral-1", ThreadChannelState::Idle, Vec::new());
        assert_eq!(svc.bus_shard_count(), 0);

        for i in 0..(INITIAL_SWEEP_THRESHOLD * 3) {
            drop(svc.subscribe_thread(&format!("churn-{i}")));
            assert!(svc.bus_shard_count() <= INITIAL_SWEEP_THRESHOLD);
        }

        // With > INITIAL_SWEEP_THRESHOLD live threads, watermark grows to avoid sweeping every miss.
        let active: Vec<_> = (0..(INITIAL_SWEEP_THRESHOLD + 8))
            .map(|i| svc.subscribe_thread(&format!("live-{i}")))
            .collect();
        assert!(svc.events.lock_shards().next_sweep >= INITIAL_SWEEP_THRESHOLD * 2);
        drop(active);
        // Once dropped and threshold is reached again, dead shards are swept and watermark resets.
        for i in 0..(INITIAL_SWEEP_THRESHOLD * 3) {
            drop(svc.subscribe_thread(&format!("drain-{i}")));
        }
        assert!(svc.bus_shard_count() <= INITIAL_SWEEP_THRESHOLD);
    }
}
