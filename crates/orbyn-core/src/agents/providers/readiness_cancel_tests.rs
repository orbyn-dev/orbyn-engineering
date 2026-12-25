use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

use orbyn_contracts::{EngineCapabilities, EngineTier};
use tokio::sync::Notify;

use super::super::lock_ledger;
use super::models;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::error::{CoreError, Result};
use crate::{Core, CoreConfig};

struct GatedDriver {
    block: Arc<AtomicBool>,
    started: Arc<Notify>,
    release: Arc<Notify>,
    model_calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl EngineDriver for GatedDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "gated-readiness".into(),
            name: "Gated Readiness".into(),
            tier: EngineTier::Acp,
            capabilities: EngineCapabilities::default(),
        }
    }

    async fn probe(&self) -> EngineProbe {
        if self.block.swap(false, SeqCst) {
            self.started.notify_one();
            self.release.notified().await;
        }
        EngineProbe {
            path: Some("/bin/gated".into()),
            version: Some("1.0.0".into()),
            ..Default::default()
        }
    }

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        self.model_calls.fetch_add(1, SeqCst);
        Ok(Some(ModelCatalog::engine(vec![
            models(&["m1"]).models.remove(0),
        ])))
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
async fn cancelled_readiness_probe_releases_in_flight_slot_and_fallback_skips_refresh() {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.engines.known_engine_ids = Some(Vec::new());
    let core = Arc::new(Core::open(cfg).unwrap());
    let (block, started, release, model_calls) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
        Arc::new(AtomicUsize::new(0)),
    );
    core.engines.register(Arc::new(GatedDriver {
        block: Arc::clone(&block),
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        model_calls: Arc::clone(&model_calls),
    }));

    // Prime model cache so refresh=false reuses cached models.
    core.engine_models("gated-readiness", false).await.unwrap();
    assert_eq!(model_calls.load(SeqCst), 1);

    // While a probe is in-flight, fallback refresh=true must use cached models (refresh=false).
    assert_eq!(
        lock_ledger(&core.readiness).begin_probe("gated-readiness"),
        Some(0)
    );
    let _ = core
        .engine_readiness("gated-readiness", true)
        .await
        .unwrap();
    assert_eq!(
        model_calls.load(SeqCst),
        1,
        "in-flight fallback must skip live model refresh"
    );
    lock_ledger(&core.readiness).abandon_probe("gated-readiness");

    // Cancelling engine_readiness mid-probe must release the in_flight slot via Drop guard.
    block.store(true, SeqCst);
    let task_core = Arc::clone(&core);
    let handle =
        tokio::spawn(async move { task_core.engine_readiness("gated-readiness", true).await });
    started.notified().await;
    assert!(lock_ledger(&core.readiness).in_flight("gated-readiness"));
    handle.abort();
    let _ = handle.await;
    assert!(
        !lock_ledger(&core.readiness).in_flight("gated-readiness"),
        "cancelling engine_readiness must release the in_flight slot"
    );

    let published = core
        .engine_readiness("gated-readiness", false)
        .await
        .unwrap();
    assert!(
        lock_ledger(&core.readiness)
            .record("gated-readiness")
            .is_some()
    );
    assert_eq!(published.engine, "gated-readiness");
}

#[tokio::test]
async fn engine_readiness_propagates_engine_models_store_errors() {
    struct DropSettingsOnModels {
        db_path: std::path::PathBuf,
    }

    #[async_trait::async_trait]
    impl EngineDriver for DropSettingsOnModels {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: "drop-settings-readiness".into(),
                name: "Drop Settings Readiness".into(),
                tier: EngineTier::Acp,
                capabilities: EngineCapabilities::default(),
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: Some("/bin/drop-settings".into()),
                version: Some("1.0.0".into()),
                ..Default::default()
            }
        }

        async fn models(&self) -> Result<Option<ModelCatalog>> {
            let conn = rusqlite::Connection::open(&self.db_path).unwrap();
            conn.execute_batch("DROP TABLE settings").unwrap();
            Ok(Some(ModelCatalog::engine(vec![
                models(&["m1"]).models.remove(0),
            ])))
        }

        async fn start_run(
            &self,
            _: RunSpec,
            _: tokio::sync::mpsc::Sender<EngineEvent>,
        ) -> Result<RunHandle> {
            Err(CoreError::Unsupported("no run".into()))
        }
    }

    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.engines.known_engine_ids = Some(Vec::new());
    let db_path = dir.path().join("orbyn.sqlite3");
    let core = Core::open(cfg).unwrap();
    core.engines
        .register(Arc::new(DropSettingsOnModels { db_path }));

    let err = core
        .engine_readiness("drop-settings-readiness", true)
        .await
        .expect_err("engine_models store error must propagate from engine_readiness");
    assert!(
        err.to_string().contains("no such table: settings"),
        "expected missing settings table store error, got {err:?}"
    );
}
