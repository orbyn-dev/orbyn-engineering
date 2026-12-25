use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use orbyn_contracts::{EngineCapabilities, EngineStatus, EngineTier};
use tokio::sync::{Barrier, Notify};

use super::super::latest_versions::{LookupOptions, ProviderLatestVersions};
use super::latest_swr::{has_manager, swr_spawn};
use crate::agents::driver::*;
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::error::{CoreError, Result};
use crate::host::terminal::TerminalManager;
use crate::store::Store;
use crate::testing::TempDir;

struct TestDriver(
    &'static str,
    Option<Arc<Barrier>>,
    Option<(Arc<AtomicUsize>, Arc<Notify>, Arc<Notify>)>,
);

#[async_trait::async_trait]
impl EngineDriver for TestDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.0.into(),
            name: self.0.into(),
            tier: EngineTier::Acp,
            capabilities: EngineCapabilities::default(),
        }
    }
    async fn probe(&self) -> EngineProbe {
        if let Some(b) = &self.1 {
            b.wait().await;
        }
        if let Some((c, s, r)) = &self.2
            && c.fetch_add(1, SeqCst) == 0
        {
            s.notify_one();
            r.notified().await;
        }
        let ver = self.2.as_ref().map_or(0, |(c, ..)| c.load(SeqCst));
        EngineProbe {
            path: Some(format!("/bin/{}", self.0).into()),
            version: Some(format!("1.0.{ver}")),
            ..Default::default()
        }
    }
    async fn start_run(
        &self,
        _: RunSpec,
        _: tokio::sync::mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }
}

#[tokio::test]
async fn concurrent_probing_and_stale_generation_invalidation() {
    let dir = TempDir::new();
    let cfg = EngineConfig {
        known_engine_ids: Some(Vec::new()),
        lookup_latest: false,
        harness_beta: false,
        ..Default::default()
    };
    let store = Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap());
    let m = Arc::new(EngineManager::new(
        store,
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        cfg,
    ));
    let (b, g) = (
        Arc::new(Barrier::new(2)),
        (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
        ),
    );
    m.register(Arc::new(TestDriver("alpha", Some(b.clone()), None)));
    m.register(Arc::new(TestDriver("beta", Some(b), None)));
    m.register(Arc::new(TestDriver("gated", None, Some(g.clone()))));

    let task = tokio::spawn({
        let m = m.clone();
        async move { m.statuses(false).await }
    });
    g.1.notified().await;
    assert!(
        m.statuses.try_lock().is_ok(),
        "mutex must be released while probing"
    );
    let rx = m.subscribe_changes();
    m.invalidate().await;
    assert!(rx.has_changed().unwrap() && m.statuses.lock().await.is_none());
    g.2.notify_waiters();
    let ver = |l: &[EngineStatus]| {
        l.iter()
            .find(|s| s.id == "gated")
            .and_then(|s| s.version.clone())
    };
    let stale = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(stale.iter().any(|s| s.id == "alpha") && stale.iter().any(|s| s.id == "beta"));
    assert_eq!(ver(&stale).as_deref(), Some("1.0.1"));
    assert!(
        m.statuses.lock().await.is_none(),
        "stale probe must not overwrite invalidated cache"
    );
    assert_eq!(
        ver(&m.statuses(false).await.unwrap()).as_deref(),
        Some("1.0.2")
    );
    let held = m.statuses.lock().await;
    m.invalidate_statuses_sync();
    drop(held);
    assert_eq!(
        ver(&m.statuses(false).await.unwrap()).as_deref(),
        Some("1.0.3")
    );
    let mgr_id = Arc::as_ptr(&m.native_operations) as usize;
    assert!(has_manager(mgr_id));
    drop(m);
    assert!(!has_manager(mgr_id));
}

#[tokio::test]
async fn fetch_latest_swr_returns_last_known_without_blocking_on_network() {
    let (cache, gate, done) = (
        Arc::new(ProviderLatestVersions::new()),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    );
    let opts = LookupOptions {
        fresh: false,
        fallback_to_stale: true,
    };
    let (c, g, d) = (cache.clone(), gate.clone(), done.clone());
    let first = swr_spawn(cache.last_known("npm:demo"), async move {
        let _ = c
            .get_or_fetch("npm:demo", opts, || async move {
                g.notified().await;
                d.notify_one();
                Some("2.3.4".into())
            })
            .await;
    });
    assert_eq!(first, None);
    tokio::task::yield_now().await;
    gate.notify_waiters();
    done.notified().await;
    tokio::task::yield_now().await;
    cache.clear();
    let c2 = cache.clone();
    let second = swr_spawn(cache.last_known("npm:demo"), async move {
        let _ = c2
            .get_or_fetch("npm:demo", opts, std::future::pending)
            .await;
    });
    assert_eq!(second.as_deref(), Some("2.3.4"));
}
