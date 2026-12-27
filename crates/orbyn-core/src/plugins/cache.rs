use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PathStamp {
    modified: SystemTime,
    len: Option<u64>,
}

struct Entry<K, V> {
    key: K,
    value: V,
    stamps: Vec<Option<PathStamp>>,
    at: Instant,
    refreshing: bool,
}

pub(crate) struct SwrCache<K: 'static, V: 'static> {
    ttl: Duration,
    cap: usize,
    epoch: AtomicU64,
    entries: Mutex<VecDeque<Entry<K, V>>>,
}

struct RefreshGuard<'a, K: Eq + 'static, V: 'static>(&'a SwrCache<K, V>, Option<(K, u64)>);

impl<K: Eq + 'static, V: 'static> Drop for RefreshGuard<'_, K, V> {
    fn drop(&mut self) {
        if let Some((key, start_gen)) = self.1.take() {
            let mut q = self.0.entries.lock().unwrap_or_else(|e| e.into_inner());
            if self.0.epoch.load(SeqCst) == start_gen
                && let Some(entry) = q.iter_mut().find(|e| e.key == key)
            {
                entry.refreshing = false;
            }
        }
    }
}

impl<K: Clone + Eq + Send + Sync + 'static, V: Clone + Send + Sync + 'static> SwrCache<K, V> {
    pub(crate) const fn new(ttl: Duration, cap: usize) -> Self {
        Self {
            ttl,
            cap,
            epoch: AtomicU64::new(0),
            entries: Mutex::new(VecDeque::new()),
        }
    }

    pub(crate) fn invalidate(&self) {
        self.epoch.fetch_add(1, SeqCst);
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    fn store(&self, key: K, value: V, stamps: Vec<Option<PathStamp>>, start_gen: u64) {
        let mut q = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if self.epoch.load(SeqCst) != start_gen {
            return;
        }
        q.retain(|e| e.key != key);
        if q.len() >= self.cap {
            q.pop_front();
        }
        q.push_back(Entry {
            key,
            value,
            stamps,
            at: Instant::now(),
            refreshing: false,
        });
    }

    pub(crate) fn get_or_scan(
        &'static self,
        key: K,
        stamps_of: fn(&K) -> Vec<Option<PathStamp>>,
        scan: fn(&K) -> V,
    ) -> V {
        let start_gen = self.epoch.load(SeqCst);
        let stamps = stamps_of(&key);
        {
            let mut q = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = q.iter_mut().find(|e| e.key == key && e.stamps == stamps) {
                if e.at.elapsed() < self.ttl || e.refreshing {
                    return e.value.clone();
                }
                if let Ok(h) = tokio::runtime::Handle::try_current() {
                    e.refreshing = true;
                    let stale = e.value.clone();
                    drop(q);
                    h.spawn_blocking(move || {
                        let mut guard = RefreshGuard(self, Some((key.clone(), start_gen)));
                        let bg_stamps = stamps_of(&key);
                        let value = scan(&key);
                        self.store(key, value, bg_stamps, start_gen);
                        guard.1 = None;
                    });
                    return stale;
                }
            }
        }
        let fresh = scan(&key);
        self.store(key, fresh.clone(), stamps, start_gen);
        fresh
    }
}

fn is_racy_dir(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .ok()
        .is_none_or(|age| age < Duration::from_secs(2))
}

fn dir_count(path: &Path) -> Option<u64> {
    Some(std::fs::read_dir(path).ok()?.filter_map(Result::ok).count() as u64)
}

pub(crate) fn mtimes(paths: impl IntoIterator<Item = PathBuf>) -> Vec<Option<PathStamp>> {
    let now = SystemTime::now();
    paths
        .into_iter()
        .map(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            let modified = meta.modified().ok()?;
            let len = if meta.is_dir() {
                if is_racy_dir(modified, now) {
                    Some(dir_count(&p)?)
                } else {
                    None
                }
            } else {
                Some(meta.len())
            };
            Some(PathStamp { modified, len })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[test]
    fn swr_cache_hits_invalidates_and_samples_before_scan() {
        static CACHE: SwrCache<PathBuf, Vec<u8>> = SwrCache::new(Duration::from_secs(30), 4);
        static SCANS: AtomicUsize = AtomicUsize::new(0);
        CACHE.invalidate();
        let dir = crate::testing::TempDir::new();
        let p = dir.path().join("config.json");
        std::fs::write(&p, "v1").unwrap();
        let stamps = |p: &PathBuf| mtimes([p.clone()]);
        let scan = |p: &PathBuf| {
            let n = SCANS.fetch_add(1, SeqCst);
            let out = std::fs::read(p).unwrap_or_default();
            if n == 1 {
                std::fs::write(p, "v2-during-scan").unwrap();
            } else if n == 3 {
                CACHE.invalidate();
            }
            out
        };
        assert_eq!(CACHE.get_or_scan(p.clone(), stamps, scan), b"v1");
        assert_eq!(CACHE.get_or_scan(p.clone(), stamps, scan), b"v1");
        assert_eq!(SCANS.load(SeqCst), 1);
        CACHE.invalidate();
        // Scan #1 sees "v1" then mutates to "v2"; pre-scan stamp ensures next read rescans.
        assert_eq!(CACHE.get_or_scan(p.clone(), stamps, scan), b"v1");
        assert_eq!(
            CACHE.get_or_scan(p.clone(), stamps, scan),
            b"v2-during-scan"
        );
        assert_eq!(SCANS.load(SeqCst), 3);
        // Scan #3 invokes invalidate() mid-scan; stale result must not stay cached.
        CACHE.invalidate();
        let _ = CACHE.get_or_scan(p.clone(), stamps, scan);
        let _ = CACHE.get_or_scan(p, stamps, scan);
        assert_eq!(SCANS.load(SeqCst), 5);
        // Fresh directory within 2s racy window catches new entries even on coarse mtime ticks.
        let folder = dir.path().join("plugins");
        std::fs::create_dir(&folder).unwrap();
        let s0 = mtimes([folder.clone()]);
        assert_eq!(s0[0].as_ref().and_then(|s| s.len), Some(0));
        std::fs::write(folder.join("a.json"), "{}").unwrap();
        let s1 = mtimes([folder]);
        assert_eq!(s1[0].as_ref().and_then(|s| s.len), Some(1));
        assert_ne!(s0, s1);
        let now = SystemTime::now();
        assert!(is_racy_dir(now, now) && !is_racy_dir(now - Duration::from_secs(3), now));
    }

    #[tokio::test]
    async fn single_flight_swr_and_panic_guard_recover() {
        static CACHE: SwrCache<u32, u32> = SwrCache::new(Duration::ZERO, 4);
        static STEP: AtomicUsize = AtomicUsize::new(0);
        static GATE: Mutex<Option<tokio::sync::oneshot::Receiver<()>>> = Mutex::new(None);
        CACHE.invalidate();
        let stamps = |_: &u32| Vec::new();
        let scan = |_: &u32| {
            let n = STEP.fetch_add(1, SeqCst);
            if n == 1
                && let Some(rx) = GATE.lock().unwrap().take()
            {
                let _ = rx.blocking_recv();
            }
            if n == 2 {
                panic!("simulated scan panic");
            }
            (n + 1) as u32
        };
        assert_eq!(CACHE.get_or_scan(1, stamps, scan), 1);
        let (tx, rx) = tokio::sync::oneshot::channel();
        *GATE.lock().unwrap() = Some(rx);
        // Concurrent expired reads coalesce to 1 background scan while returning stale `1`.
        assert_eq!(CACHE.get_or_scan(1, stamps, scan), 1);
        assert_eq!(CACHE.get_or_scan(1, stamps, scan), 1);
        let _ = tx.send(());
        // A public read with zero TTL starts another scan. Observe completion
        // without changing the cache before checking the single-flight count.
        async fn wait_for_idle() {
            tokio::time::timeout(Duration::from_secs(2), async {
                while CACHE.entries.lock().unwrap()[0].refreshing {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("cache refresh did not settle");
        }
        wait_for_idle().await;
        assert_eq!(STEP.load(SeqCst), 2);
        // Next expired read panics (`n == 2`); RefreshGuard clears `refreshing` so `n == 3` runs.
        assert_eq!(CACHE.get_or_scan(1, stamps, scan), 2);
        wait_for_idle().await;
        assert_eq!(STEP.load(SeqCst), 3);
        assert_eq!(CACHE.get_or_scan(1, stamps, scan), 2);
        wait_for_idle().await;
        assert_eq!(STEP.load(SeqCst), 4);
        assert_eq!(CACHE.get_or_scan(1, stamps, scan), 4);
    }
}
