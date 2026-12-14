//! Wakes followers after a commit. It carries only the newest `seq`; followers
//! always read events from the log, so a slow reader can neither miss nor
//! reorder anything, and there is no second copy of an event to keep in step.

use std::collections::HashMap;
use std::sync::Mutex;

use tokio::sync::watch;

const PRUNE_THRESHOLD: usize = 64;

#[derive(Default)]
pub struct EventHub {
    threads: Mutex<HashMap<String, watch::Sender<i64>>>,
}

impl EventHub {
    pub fn subscribe(&self, thread_id: &str) -> watch::Receiver<i64> {
        let mut threads = self.lock();
        if !threads.contains_key(thread_id) && threads.len() >= PRUNE_THRESHOLD {
            threads.retain(|_, sender| sender.receiver_count() > 0);
        }
        threads
            .entry(thread_id.to_owned())
            .or_insert_with(|| watch::channel(0).0)
            .subscribe()
    }

    /// Removes idle thread channels with no active receivers and returns the removed count.
    pub fn prune_idle(&self) -> usize {
        let mut threads = self.lock();
        let before = threads.len();
        threads.retain(|_, sender| sender.receiver_count() > 0);
        before - threads.len()
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Called only after the event is durable.
    pub fn committed(&self, thread_id: &str, seq: i64) {
        let threads = self.lock();
        if let Some(sender) = threads.get(thread_id) {
            sender.send_if_modified(|current| {
                let advanced = seq > *current;
                if advanced {
                    *current = seq;
                }
                advanced
            });
        }
    }

    pub fn remove(&self, thread_id: &str) {
        self.lock().remove(thread_id);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, watch::Sender<i64>>> {
        self.threads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_idle_drops_unobserved_entries_while_keeping_active_receivers() {
        let hub = EventHub::default();
        assert!(hub.is_empty());

        let active_rx = hub.subscribe("t-active");
        let dropped_rx = hub.subscribe("t-dropped");
        assert_eq!(hub.len(), 2);

        drop(dropped_rx);
        assert_eq!(hub.prune_idle(), 1);
        assert_eq!(hub.len(), 1);

        hub.committed("t-active", 42);
        assert!(*active_rx.borrow() == 42);
    }

    #[test]
    fn subscribe_bounds_entry_growth_across_short_lived_threads() {
        let hub = EventHub::default();
        for index in 0..128 {
            let rx = hub.subscribe(&format!("short-lived-{index}"));
            drop(rx);
        }
        assert!(
            hub.len() <= PRUNE_THRESHOLD,
            "expected hub len <= {PRUNE_THRESHOLD}, got {}",
            hub.len()
        );
    }
}
