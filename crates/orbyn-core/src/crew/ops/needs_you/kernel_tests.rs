//! Kernel query tests for `crew.needs_you.read.v1` (`ScopeKind::Device`).

use std::sync::{Arc, Mutex, mpsc};
use std::{thread, time::Duration};

use super::kernel::{
    NEEDS_YOU_PLUGIN, NeedsYouReadQuery, NeedsYouReader, QUERY_KEY, load_needs_you,
    register_kernel, register_kernel_with_loader,
};
use crate::app::{Core, CoreConfig};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, Call, CallCancel, CallOptions, CancelToken, HOST_API, KernelError, Outcome,
    QueryHandler, Registry, RegistryBuilder, ScopeKind,
};

fn open(reads: Option<&[&str]>, preview: bool) -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    (cfg.crew_preview, cfg.crew_confine_workers) = (preview, false);
    if let Some(keys) = reads {
        cfg.kernel_reads = keys.iter().map(|k| (*k).to_owned()).collect();
    }
    (Core::open(cfg).unwrap(), dir)
}
fn reg(f: impl FnOnce(&mut RegistryBuilder)) -> Registry {
    let mut b = RegistryBuilder::new();
    f(&mut b);
    b.build().unwrap()
}
fn seed(core: &Core, dir: &crate::testing::TempDir) -> String {
    let p = crate::crew::fixtures::project(core, &dir.path().to_string_lossy(), "NeedsYou", false);
    let s = &core.store;
    s.trust_project(&p.id, "test").unwrap();
    let cfg = serde_json::json!({ "branch": "main" });
    let spec = crate::store::NewBackground {
        project_id: &p.id,
        name: "Review watch",
        template: "fix_failing_ci",
        trigger_kind: "ci_failure",
        trigger_settings: &cfg,
        budget_turns: 10,
        budget_minutes: 30,
        daily_runs: 0,
        daily_turns: 0,
        utc_offset_minutes: 0,
    };
    let bg = s.create_background_crew(&spec, "user").unwrap();
    s.set_background_enabled(&bg.id, true, "user").unwrap();
    let run = s.start_background_run(&bg.id).unwrap();
    let end = crate::store::RunEnd::NeedsReview("Ready.");
    s.end_background_run(&run.id, end).unwrap();
    run.id
}
#[test]
fn opt_in_default_parity_and_rollback() {
    let r = reg(|b| register_kernel(b).unwrap());
    let d = &r.plugins()[0].descriptor;
    assert_eq!((d.id, d.provides), ("orbyn.crew.needs-you", QUERY_KEY));
    assert_eq!((d.host_api, d.scope), (HOST_API, ScopeKind::Device));
    let a = r.plugins()[0].availability.state;
    assert_eq!(a, AvailabilityState::Eligible);
    for (sel, want) in [
        (None, AvailabilityState::Eligible),
        (Some(&[][..]), AvailabilityState::Unavailable),
    ] {
        let (core, dir) = open(sel, true);
        let _ = seed(&core, &dir);
        let got = core.crew_needs_you().unwrap();
        assert_eq!(got, core.crew_needs_you_original().unwrap());
        assert!(core.kernel.observations().is_empty());
        let st = core.kernel.read_availability::<NeedsYouReadQuery>().state;
        assert_eq!(st, want);
    }
    let (mut core, dir) = open(Some(&[QUERY_KEY]), true);
    let run_id = seed(&core, &dir);
    let orig = core.crew_needs_you_original().unwrap();
    let actual = core.crew_needs_you().unwrap();
    assert!(actual.items.iter().any(|i| i.id == run_id));
    let a = serde_json::to_vec(&actual).unwrap();
    assert_eq!(a, serde_json::to_vec(&orig).unwrap());
    let o = &core.kernel.observations()[0];
    assert_eq!((o.plugin_id, o.query_key), (NEEDS_YOU_PLUGIN.id, QUERY_KEY));
    assert_eq!((o.scope, o.outcome), (ScopeKind::Device, Outcome::Ok));
    let st = core.kernel.read_availability::<NeedsYouReadQuery>().state;
    assert_eq!(st, AvailabilityState::Ready);
    core.config.kernel_reads.retain(|k| k != QUERY_KEY);
    assert_eq!(core.crew_needs_you().unwrap(), actual);
    assert_eq!(core.kernel.observations().len(), 1);
}
#[test]
fn refusals_propagate_without_fallback() {
    let (off, _dir) = open(Some(&[QUERY_KEY]), false);
    assert!(matches!(off.crew_needs_you(), Err(CoreError::NotFound(_))));
    assert!(off.kernel.observations().is_empty());
    let (mut core, dir) = open(Some(&[QUERY_KEY]), true);
    let _ = seed(&core, &dir);
    let untrust = |_: &NeedsYouReader<'_>, _: CallCancel<'_>| Err(CoreError::FolderUntrusted);
    core.kernel = reg(|b| register_kernel_with_loader(b, untrust).unwrap());
    let err = core.crew_needs_you();
    assert!(matches!(err, Err(CoreError::FolderUntrusted)));
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Refused);
    let missing = |_: &NeedsYouReader<'_>, _: CallCancel<'_>| Err(CoreError::NotFound("x".into()));
    core.kernel = reg(|b| register_kernel_with_loader(b, missing).unwrap());
    assert!(matches!(core.crew_needs_you(), Err(CoreError::NotFound(_))));
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Refused);
}
#[tokio::test]
async fn cancellation_failure_and_shutdown_drain_fall_back() {
    let (mut core, dir) = open(Some(&[QUERY_KEY]), true);
    let _ = seed(&core, &dir);
    let expected = core.crew_needs_you_original().unwrap();
    let reader = core.needs_you_reader().unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    let direct = load_needs_you(&reader, CallCancel::from_token(&cancel));
    assert!(matches!(direct, Err(CoreError::Internal(_))));
    let opts = CallOptions {
        cancel: Some(&cancel),
        deadline: None,
    };
    let res = core
        .kernel
        .invoke_with::<NeedsYouReadQuery>(reader, (), opts);
    assert!(matches!(res, Err(KernelError::Cancelled { .. })));
    let fail = |_: &NeedsYouReader<'_>, _: CallCancel<'_>| Err(CoreError::Internal("boom".into()));
    core.kernel = reg(|b| register_kernel_with_loader(b, fail).unwrap());
    assert_eq!(core.crew_needs_you().unwrap(), expected);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Failed);
    struct Block(Arc<Mutex<mpsc::Sender<()>>>);
    impl QueryHandler<NeedsYouReadQuery> for Block {
        fn read(&self, call: Call<'_, NeedsYouReadQuery>) -> Result<orbyn_contracts::NeedsYouList> {
            let _ = self.0.lock().unwrap().send(());
            while !call.cancel.is_cancelled() {
                thread::yield_now();
            }
            Ok(orbyn_contracts::NeedsYouList {
                count: 0,
                items: vec![],
            })
        }
    }
    let (etx, erx) = mpsc::channel();
    let entered = Arc::new(Mutex::new(etx));
    core.kernel = reg(|b| {
        b.register_query::<NeedsYouReadQuery>(NEEDS_YOU_PLUGIN, move |_| {
            Ok(Box::new(Block(Arc::clone(&entered))) as Box<dyn QueryHandler<NeedsYouReadQuery>>)
        })
        .unwrap();
    });
    let core = Arc::new(core);
    let c = Arc::clone(&core);
    let worker = thread::spawn(move || c.crew_needs_you());
    erx.recv_timeout(Duration::from_secs(10)).unwrap();
    core.shutdown().await;
    assert_eq!(worker.join().unwrap().unwrap(), expected);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Cancelled);
    let st = core.kernel.read_availability::<NeedsYouReadQuery>().state;
    assert_eq!(st, AvailabilityState::Stopped);
    assert_eq!(core.crew_needs_you().unwrap(), expected);
}
