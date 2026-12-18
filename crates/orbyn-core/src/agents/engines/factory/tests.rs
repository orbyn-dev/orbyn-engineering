use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use orbyn_contracts::{EngineTier, ProviderInstance};

use super::*;
use crate::agents::driver::{EngineDriver, InstanceEnv};
use crate::agents::engines::stand_in::StandIn;
use crate::agents::engines::{EngineConfig, EngineManager};
use crate::error::Result;
use crate::host::terminal::TerminalManager;
use crate::store::Store;
use crate::testing::TempDir;

struct StubFactory(&'static str, &'static str, Arc<AtomicUsize>);

impl StubFactory {
    fn new(id: &'static str, family: &'static str) -> Arc<Self> {
        Arc::new(Self(id, family, Arc::new(AtomicUsize::new(0))))
    }
}

impl DriverFactory for StubFactory {
    fn id(&self) -> &'static str {
        self.0
    }
    fn family(&self) -> &'static str {
        self.1
    }
    fn build_base(
        &self,
        _: &DriverFactoryContext<'_>,
        _: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        self.2.fetch_add(1, Ordering::SeqCst);
        Ok(Some(StandIn::new(self.1, Vec::new(), Arc::default())))
    }
    fn build_instance(
        &self,
        _: &DriverFactoryContext<'_>,
        _: &ProviderInstance,
        _: Option<&str>,
        _: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        self.2.fetch_add(1, Ordering::SeqCst);
        Ok(Some(StandIn::new(self.1, Vec::new(), Arc::default())))
    }
}

fn manager_with(
    dir: &TempDir,
    sel: KernelDriverSelector,
    factories: &[Arc<StubFactory>],
) -> EngineManager {
    let mut b = DriverFactoryBuilder::new();
    for f in factories {
        b.register(f.clone()).unwrap();
    }
    let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
    let terms = Arc::new(TerminalManager::default());
    let (http, cfg) = (reqwest::Client::new(), EngineConfig::default());
    EngineManager::new(store, terms, http, cfg).with_driver_registry(b.build(sel))
}

#[test]
fn parse_kernel_drivers_handles_legacy_registered_and_family_lists() {
    let legacy = [None, Some(""), Some(" "), Some("legacy"), Some("LEGACY")];
    let falsy = [Some("0"), Some("false"), Some("off"), Some(" , ")];
    for raw in legacy.into_iter().chain(falsy) {
        assert_eq!(parse_kernel_drivers(raw), KernelDriverSelector::Legacy);
    }
    let reg = [Some("registered"), Some("REGISTERED"), Some("1")];
    let on = [Some("true"), Some("on"), Some("*"), Some("claude, *")];
    for raw in reg.into_iter().chain(on) {
        let parsed = parse_kernel_drivers(raw);
        assert_eq!(parsed, KernelDriverSelector::RegisteredAll);
    }
    let only = parse_kernel_drivers(Some(" Claude , CODEX , claude , , "));
    let want = KernelDriverSelector::Only(vec!["claude".into(), "codex".into()]);
    assert_eq!(only, want);
}

#[test]
fn builder_rejects_duplicate_ids_families_and_empty_names() {
    let mut b = DriverFactoryBuilder::new();
    let f = StubFactory::new;
    b.register(f("k.claude.v1", "claude")).expect("first");
    assert!(b.register(f("k.claude.v1", "codex")).is_err());
    assert!(b.register(f("k.claude.v2", "claude")).is_err());
    assert!(b.register(f("", "cursor")).is_err());
    let reg = b.build(KernelDriverSelector::RegisteredAll);
    assert_eq!(reg.active_families(), vec!["claude"]);
}

#[test]
fn selector_controls_legacy_only_and_registered_all_activation() {
    let claude = StubFactory::new("k.claude.v1", "claude");
    let codex = StubFactory::new("k.codex.v1", "codex");
    let pair = [claude.clone(), codex.clone()];

    let dir = TempDir::new();
    let legacy_mgr = manager_with(&dir, KernelDriverSelector::Legacy, &pair);
    assert!(!legacy_mgr.driver_registry().is_active_for("claude"));
    let tier = legacy_mgr.driver("claude").unwrap().descriptor().tier;
    assert_eq!(tier, EngineTier::Native);
    assert_eq!(claude.2.load(Ordering::SeqCst), 0);

    let only = KernelDriverSelector::Only(vec!["claude".into()]);
    let only_mgr = manager_with(&dir, only, &pair);
    assert!(only_mgr.driver_registry().is_active_for("claude"));
    assert!(!only_mgr.driver_registry().is_active_for("codex"));
    let c_tier = only_mgr.driver("claude").unwrap().descriptor().tier;
    let x_tier = only_mgr.driver("codex").unwrap().descriptor().tier;
    assert_eq!((c_tier, x_tier), (EngineTier::Terminal, EngineTier::Native));
    assert_eq!(claude.2.load(Ordering::SeqCst), 1);
    assert_eq!(codex.2.load(Ordering::SeqCst), 0);
}

#[test]
fn force_legacy_drivers_routes_new_lookups_to_legacy_while_preserving_pinned_arc() {
    let dir = TempDir::new();
    let claude = StubFactory::new("k.claude.v1", "claude");
    let slice = std::slice::from_ref(&claude);
    let mgr = manager_with(&dir, KernelDriverSelector::RegisteredAll, slice);
    assert_eq!(
        mgr.factory_context().config.kernel_drivers,
        KernelDriverSelector::RegisteredAll
    );
    let pinned = mgr.driver("claude").unwrap();
    assert_eq!(pinned.descriptor().tier, EngineTier::Terminal);
    assert_eq!(claude.2.load(Ordering::SeqCst), 1);
    mgr.force_legacy_drivers();
    assert!(mgr.driver_registry().is_legacy_forced());
    assert!(!mgr.driver_registry().is_active_for("claude"));
    assert!(mgr.driver_registry().active_families().is_empty());
    let after = mgr.driver("claude").unwrap();
    assert_eq!(pinned.descriptor().tier, EngineTier::Terminal);
    assert_eq!(after.descriptor().tier, EngineTier::Native);
    assert!(!Arc::ptr_eq(&pinned, &after));
    assert_eq!(claude.2.load(Ordering::SeqCst), 1);
}

#[test]
fn register_override_takes_precedence_before_and_after_force_legacy() {
    let dir = TempDir::new();
    let claude = StubFactory::new("k.claude.v1", "claude");
    let slice = std::slice::from_ref(&claude);
    let mgr = manager_with(&dir, KernelDriverSelector::RegisteredAll, slice);
    let mock: Arc<dyn EngineDriver> = StandIn::new("claude", Vec::new(), Arc::default());
    mgr.register(mock.clone());
    assert!(Arc::ptr_eq(&mgr.driver("claude").unwrap(), &mock));
    mgr.force_legacy_drivers();
    assert!(Arc::ptr_eq(&mgr.driver("claude").unwrap(), &mock));
    let listed = mgr.all_drivers_with(|_| false).unwrap();
    assert!(listed.iter().any(|d| Arc::ptr_eq(d, &mock)));
    assert_eq!(claude.2.load(Ordering::SeqCst), 0);
}
