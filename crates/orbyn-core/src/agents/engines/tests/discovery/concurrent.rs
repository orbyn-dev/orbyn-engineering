use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, RunHandle, RunSpec,
};
use crate::error::{CoreError, Result};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Barrier;

struct GatedDriver {
    id: String,
    entered: Arc<Barrier>,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl EngineDriver for GatedDriver {
    fn descriptor(&self) -> EngineDescriptor {
        let mut descriptor = super::super::KeyedDriver {
            key: None,
            failing: false,
            empty: false,
        }
        .descriptor();
        descriptor.id = self.id.clone();
        descriptor
    }
    async fn probe(&self) -> EngineProbe {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.wait().await;
        EngineProbe::default()
    }
    async fn start_run(
        &self,
        _spec: RunSpec,
        _events: tokio::sync::mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }
}

#[tokio::test]
async fn concurrent_probes_leave_cached_reads_and_invalidation_unblocked() {
    let dir = crate::testing::TempDir::new();
    let engines = super::super::manager(&dir);
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(Barrier::new(3));
    for id in ["gate-one", "gate-two"] {
        engines.register(Arc::new(GatedDriver {
            id: id.to_owned(),
            calls: calls.clone(),
            entered: entered.clone(),
        }));
    }
    engines.statuses.seed(Vec::new());
    let exercise = async {
        while calls.load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
        assert!(engines.statuses(false).await.unwrap().is_empty());
        engines.invalidate().await;
        entered.wait().await;
        // Invalidation fences the first pair of probes. Only the second can publish.
        entered.wait().await;
    };
    let (statuses, ()) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(engines.statuses(true), exercise)
    })
    .await
    .expect("both probes must enter before the barrier is released");
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    let statuses = statuses.unwrap();
    assert_eq!(
        statuses
            .iter()
            .filter(|s| s.id.starts_with("gate-"))
            .count(),
        2
    );
    assert_eq!(engines.statuses(false).await.unwrap().len(), statuses.len());
}
