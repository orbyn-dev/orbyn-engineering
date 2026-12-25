use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

const SWEEP_THRESHOLD: usize = 64;

/// Bounded per-repository mutex registry backed by `Weak<tokio::sync::Mutex<()>>`.
///
/// Active locks stay strongly held by callers so concurrent note writes for the same repository
/// always share one mutex and can never be evicted while in use; dead entries (`strong_count() == 0`)
/// are swept on acquire once the map reaches `sweep_threshold`.
pub(super) struct NoteLockMap {
    locks: Mutex<HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>>,
    sweep_threshold: usize,
}

impl NoteLockMap {
    pub(super) fn new() -> Self {
        Self::with_threshold(SWEEP_THRESHOLD)
    }

    fn with_threshold(sweep_threshold: usize) -> Self {
        Self {
            locks: Mutex::new(HashMap::new()),
            sweep_threshold,
        }
    }

    pub(super) fn acquire(&self, key: PathBuf) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = locks.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        if locks.len() >= self.sweep_threshold {
            locks.retain(|_, weak| weak.strong_count() > 0);
        }
        let mutex = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(key, Arc::downgrade(&mutex));
        mutex
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn dead_entries_are_swept_while_live_entries_stay_pinned() {
        let map = NoteLockMap::with_threshold(4);
        let live = map.acquire(PathBuf::from("/repo/live"));
        for i in 0..20 {
            drop(map.acquire(PathBuf::from(format!("/repo/ephemeral-{i}"))));
            assert!(map.locks.lock().unwrap().len() <= 5);
        }
        let same = map.acquire(PathBuf::from("/repo/live"));
        assert!(Arc::ptr_eq(&live, &same));
    }

    #[tokio::test]
    async fn active_lock_serializes_concurrent_callers_across_sweeps() {
        let map = Arc::new(NoteLockMap::with_threshold(2));
        let key = PathBuf::from("/repo/shared");
        let first = map.acquire(key.clone());
        let guard = first.lock().await;

        // Churn unrelated keys to force sweeps while `key` is actively held.
        for i in 0..8 {
            drop(map.acquire(PathBuf::from(format!("/repo/tmp-{i}"))));
        }

        let second = map.acquire(key);
        assert!(Arc::ptr_eq(&first, &second));

        let entered = Arc::new(AtomicUsize::new(0));
        let flag = Arc::clone(&entered);
        let waiter = tokio::spawn(async move {
            let _g = second.lock().await;
            flag.fetch_add(1, Ordering::SeqCst);
        });
        tokio::task::yield_now().await;
        assert_eq!(entered.load(Ordering::SeqCst), 0);
        drop(guard);
        waiter.await.unwrap();
        assert_eq!(entered.load(Ordering::SeqCst), 1);
    }
}
