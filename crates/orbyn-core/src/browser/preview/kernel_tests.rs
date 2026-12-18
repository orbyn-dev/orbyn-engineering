//! Parity, scope/checkout isolation, cancellation, shutdown drain, and independent rollback
//! tests for `browser.previews.read.v1` and `browser.local_servers.adapter.v1`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use orbyn_contracts::BrowserProfile;
use serde_json::json;

use super::kernel::*;
use super::lock;
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, Call, CallOptions, CancelToken, KernelError, Outcome, QueryHandler,
    RegistryBuilder,
};
use crate::testing::TempDir;

fn open_core(reads: &[&str], integrations: &[&str]) -> (Core, TempDir) {
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = reads.iter().map(|s| (*s).to_owned()).collect();
    cfg.kernel_integrations = integrations.iter().map(|s| (*s).to_owned()).collect();
    (Core::open(cfg).unwrap(), dir)
}

fn json_bytes<T: serde::Serialize>(v: &T) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

fn seed_thread(core: &Core, checkout: &Path) -> String {
    std::fs::create_dir_all(checkout).unwrap();
    let cwd = checkout.to_string_lossy().into_owned();
    let p = fixtures::project(core, &cwd, "PreviewKernel", false);
    let seed = fixtures::ThreadSeed::new(&p.id, "Chief", "codex", &cwd);
    fixtures::thread(core, seed).id
}

#[tokio::test]
async fn parity_and_default_off_between_legacy_and_opt_in() {
    let dir = TempDir::new();
    let def = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    let (q, a) = (BROWSER_PREVIEWS_QUERY_KEY, LOCAL_SERVERS_ADAPTER_KEY);
    assert!(!def.kernel_reads.iter().any(|k| k == q));
    assert!(!def.kernel_integrations.iter().any(|k| k == a));

    let (legacy, d1) = open_core(&[], &[]);
    let (opt, d2) = open_core(&[q], &[a]);
    assert!(!legacy.kernel_read_selected(q) && !legacy.kernel_integration_selected(a));
    assert!(opt.kernel_read_selected(q) && opt.kernel_integration_selected(a));

    assert_eq!(
        json_bytes(&legacy.browser_profiles().unwrap()),
        json_bytes(&opt.browser_profiles().unwrap())
    );

    let prefs = BTreeMap::from([(
        "preview_profiles".to_owned(),
        json!([{"id": "prof-a", "name": "Work"}, {"id": "prof-b", "name": "Research"}]),
    )]);
    legacy.set_preferences(None, &prefs).unwrap();
    opt.set_preferences(None, &prefs).unwrap();
    let tab_l = super::tests::fixture_profile_tab("prof-a").await;
    let tab_o = super::tests::fixture_profile_tab("prof-a").await;
    lock(&legacy.previews.tabs).insert("t1".into(), tab_l);
    lock(&opt.previews.tabs).insert("t1".into(), tab_o);

    let lp = legacy.browser_profiles().unwrap();
    let op = opt.browser_profiles().unwrap();
    let orig_p = opt.browser_profiles_original().unwrap();
    assert_eq!(json_bytes(&lp), json_bytes(&op));
    assert_eq!(json_bytes(&op), json_bytes(&orig_p));
    assert!(op[0].in_use && !op[1].in_use);

    let tid_l = seed_thread(&legacy, &d1.path().join("checkout"));
    let tid_o = seed_thread(&opt, &d2.path().join("checkout"));
    let ls = legacy.local_servers(&tid_l).await.unwrap();
    let os = opt.local_servers(&tid_o).await.unwrap();
    let orig_s = opt.local_servers_original(&tid_o).await.unwrap();
    assert_eq!(json_bytes(&ls), json_bytes(&os));
    assert_eq!(json_bytes(&os), json_bytes(&orig_s));

    assert!(legacy.kernel.observations().is_empty());
    let obs = opt.kernel.observations();
    assert_eq!(obs.len(), 2);
    assert!(
        obs.iter()
            .all(|o| o.query_key == q && o.outcome == Outcome::Ok)
    );
}

#[tokio::test]
async fn scope_and_checkout_folder_isolation() {
    let (legacy, _d1) = open_core(&[], &[]);
    let (opt, _d2) = open_core(&[BROWSER_PREVIEWS_QUERY_KEY], &[LOCAL_SERVERS_ADAPTER_KEY]);
    for core in [&legacy, &opt] {
        let missing = core.local_servers("unknown-thread-id").await;
        assert!(matches!(missing, Err(CoreError::NotFound(_))));
    }

    let tmp = TempDir::new();
    let checkout_raw = tmp.path().join("project");
    let nested = checkout_raw.join("apps/web");
    let outside = tmp.path().join("other-project");
    let sibling = tmp.path().join("project-sibling");
    for path in [&checkout_raw, &nested, &outside, &sibling] {
        std::fs::create_dir_all(path).unwrap();
    }
    let checkout = crate::util::canonicalize(&checkout_raw).unwrap();

    let lsof = "p101\ncnode\nn127.0.0.1:3000\np102\ncvite\nn[::1]:5173\n\
                p103\ncpython3\nn127.0.0.1:8000\np104\ncruby\nn127.0.0.1:4000\n\
                p105\ncsystemd\nn127.0.0.1:9000\n";
    let folder_of = |pid: u32| match pid {
        101 => Some(checkout_raw.clone()),
        102 => Some(nested.clone()),
        103 => Some(outside.clone()),
        104 => Some(sibling.clone()),
        _ => None,
    };

    let unix = project_lsof_servers(lsof, &checkout, folder_of);
    assert_eq!(unix.len(), 2);
    let all_in = unix
        .iter()
        .all(|s| s.in_checkout && (s.pid == 101 || s.pid == 102));
    assert!(all_in);

    // Outside and prefix-colliding sibling folders are never exposed even on Windows mode.
    let win = filter_local_servers(super::servers::parse_lsof(lsof), &checkout, true, folder_of);
    assert_eq!(win.len(), 3);
    assert!(win.iter().all(|s| s.pid != 103 && s.pid != 104));
    assert!(!win.iter().find(|s| s.pid == 105).unwrap().in_checkout);
}

#[tokio::test]
async fn call_cancel_shutdown_drain_and_independent_rollback() {
    let (mut core, dir) = open_core(&[BROWSER_PREVIEWS_QUERY_KEY], &[LOCAL_SERVERS_ADAPTER_KEY]);
    let tid = seed_thread(&core, &dir.path().join("checkout"));
    core.create_browser_profile("Work").unwrap();

    // Direct CallCancel refusal.
    let tok = CancelToken::new();
    tok.cancel();
    let opts = CallOptions {
        cancel: Some(&tok),
        deadline: None,
    };
    let reader = BrowserPreviewsReader::for_device(&core.store, &core.previews);
    let cancelled = core
        .kernel
        .invoke_with::<BrowserPreviewsReadQuery>(reader, (), opts);
    assert!(matches!(cancelled, Err(KernelError::Cancelled { .. })));

    // Independent per-key rollback: force_legacy on local servers keeps previews read active.
    core.integration_registry()
        .force_legacy(LOCAL_SERVERS_ADAPTER_KEY);
    assert!(!core.kernel_integration_selected(LOCAL_SERVERS_ADAPTER_KEY));
    assert!(core.kernel_read_selected(BROWSER_PREVIEWS_QUERY_KEY));
    let before = core.kernel.observations().len();
    let _ = core.browser_profiles().unwrap();
    assert_eq!(core.kernel.observations().len(), before + 1);

    // Independent rollback of previews read keeps local servers adapter active on a fresh core.
    let (mut c2, _d2) = open_core(&[BROWSER_PREVIEWS_QUERY_KEY], &[LOCAL_SERVERS_ADAPTER_KEY]);
    c2.config.kernel_reads.clear();
    assert!(!c2.kernel_read_selected(BROWSER_PREVIEWS_QUERY_KEY));
    assert!(c2.kernel_integration_selected(LOCAL_SERVERS_ADAPTER_KEY));
    let _ = c2.browser_profiles().unwrap();
    assert!(c2.kernel.observations().is_empty());

    // Real in-flight Core::shutdown() drain with a blocking handler.
    let expected = core.browser_profiles_original().unwrap();
    struct BlockingHandler(Arc<Mutex<mpsc::Sender<()>>>);
    impl QueryHandler<BrowserPreviewsReadQuery> for BlockingHandler {
        fn read(&self, call: Call<'_, BrowserPreviewsReadQuery>) -> Result<Vec<BrowserProfile>> {
            let _ = self.0.lock().unwrap().send(());
            while !call.cancel.is_cancelled() {
                thread::yield_now();
            }
            Err(CoreError::Internal("cancelled".into()))
        }
    }
    let (tx, rx) = mpsc::channel();
    let mut b = RegistryBuilder::new();
    let tx_shared = Arc::new(Mutex::new(tx));
    b.register_query::<BrowserPreviewsReadQuery>(BROWSER_PREVIEWS_PLUGIN, move |_| {
        Ok(Box::new(BlockingHandler(Arc::clone(&tx_shared)))
            as Box<dyn QueryHandler<BrowserPreviewsReadQuery>>)
    })
    .unwrap();
    core.kernel = b.build().unwrap();
    let core = Arc::new(core);
    let worker_core = Arc::clone(&core);
    let handle = thread::spawn(move || worker_core.browser_profiles());
    rx.recv_timeout(Duration::from_secs(10)).unwrap();

    core.shutdown().await;
    assert_eq!(handle.join().unwrap().unwrap(), expected);
    assert!(
        core.kernel
            .observations()
            .iter()
            .all(|o| o.outcome == Outcome::Cancelled)
    );
    assert_eq!(
        core.kernel
            .read_availability::<BrowserPreviewsReadQuery>()
            .state,
        AvailabilityState::Stopped
    );
    assert!(core.integration_registry().is_shutdown());
    assert!(!core.kernel_integration_selected(LOCAL_SERVERS_ADAPTER_KEY));
    assert_eq!(core.browser_profiles().unwrap(), expected);
    assert!(core.local_servers(&tid).await.is_ok());
}
