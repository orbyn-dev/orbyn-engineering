//! Kernel query tests for `crew.thread_bots.read.v1`.

use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use orbyn_contracts::{DelegatedBotSummary, RunState};

use super::roster_kernel::{
    QUERY_KEY, THREAD_BOTS_PLUGIN, ThreadBotsReadQuery, ThreadBotsReader,
    load_persisted_channel_bots, register_kernel, register_kernel_with_loader,
};
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures::{self, ThreadSeed};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, Call, CallCancel, CallOptions, CancelToken, HOST_API, KernelError, Outcome,
    QueryHandler, Registry, RegistryBuilder, ScopeKind,
};
use crate::store::{Admission, NewThread};
use crate::testing::TempDir;

fn open_with(reads: Option<&[&str]>, preview: bool) -> (Core, TempDir) {
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.crew_preview = preview;
    cfg.crew_confine_workers = false;
    if let Some(keys) = reads {
        cfg.kernel_reads = keys.iter().map(|k| (*k).to_owned()).collect();
    }
    (Core::open(cfg).unwrap(), dir)
}

fn avail(core: &Core) -> AvailabilityState {
    core.kernel.read_availability::<ThreadBotsReadQuery>().state
}

fn reg_with(install: impl FnOnce(&mut RegistryBuilder)) -> Registry {
    let mut b = RegistryBuilder::new();
    install(&mut b);
    b.build().unwrap()
}

fn sorted(mut bots: Vec<DelegatedBotSummary>) -> Vec<DelegatedBotSummary> {
    bots.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
    bots
}

fn seed(core: &Core, dir: &TempDir) -> String {
    let path = dir.path().join("project").to_string_lossy().into_owned();
    let p = fixtures::project(core, &path, "ThreadBotsKernel", false);
    core.store.trust_project(&p.id, "test").unwrap();
    let parent = fixtures::thread(core, ThreadSeed::new(&p.id, "Lead", "alpha", &path)).id;
    let child = |title: &str| {
        let nt = NewThread {
            project_id: p.id.clone(),
            title: title.into(),
            engine: "alpha".into(),
            model: None,
            cwd: path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        };
        core.store.create_thread(nt).unwrap().id
    };
    let (build, review, _) = (child("Crew @build"), child("Crew @review"), child("Helper"));
    let admit = |tid: &str| {
        let a = Admission {
            thread_id: tid,
            prompt: "p",
            actor: "crew",
        };
        core.store.admit_run(a).unwrap().id
    };
    let (r1, r2) = (admit(&build), admit(&review));
    core.store
        .finish_run(&r1, RunState::Completed, None)
        .unwrap();
    core.store
        .finish_run(&r2, RunState::Failed, Some("err"))
        .unwrap();
    parent
}

#[test]
fn parity_opt_in_default_and_rollback() {
    let reg = reg_with(|b| register_kernel(b).unwrap());
    let d = reg.plugins()[0].descriptor;
    assert_eq!((d.id, d.provides), (THREAD_BOTS_PLUGIN.id, QUERY_KEY));
    assert_eq!((d.host_api, d.scope), (HOST_API, ScopeKind::Thread));

    for sel in [None, Some(&[][..])] {
        let (core, dir) = open_with(sel, true);
        let tid = seed(&core, &dir);
        let got = sorted(core.persisted_channel_bots(&tid).unwrap());
        assert_eq!(got, sorted(core.persisted_channel_bots_original(&tid)));
        assert!(core.kernel.observations().is_empty());
    }

    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let tid = seed(&core, &dir);
    assert_eq!(avail(&core), AvailabilityState::Eligible);
    let orig = sorted(core.persisted_channel_bots_original(&tid));
    let actual = sorted(core.persisted_channel_bots(&tid).unwrap());
    assert_eq!(actual.len(), 2);
    assert_eq!(actual, orig);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Ok);
    assert_eq!(avail(&core), AvailabilityState::Ready);

    let kernel_resp = core.crew_thread_bots(&tid).unwrap();
    assert_eq!(core.kernel.observations().len(), 2);
    assert_eq!(
        core.persisted_channel_bots("bad\x00id").unwrap(),
        core.persisted_channel_bots_original("bad\x00id")
    );
    assert_eq!(core.kernel.observations().len(), 2);
    core.config.kernel_reads.clear();
    let rolled = core.crew_thread_bots(&tid).unwrap();
    assert_eq!(rolled, kernel_resp);
    assert_eq!(core.kernel.observations().len(), 2);
}

#[test]
fn refusal_and_trust_denial_propagate_without_fallback() {
    let (off, _dir) = open_with(Some(&[QUERY_KEY]), false);
    let r = off.crew_thread_bots("t");
    assert!(matches!(r, Err(CoreError::NotFound(_))));
    assert!(off.kernel.observations().is_empty());

    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let tid = seed(&core, &dir);
    let r = core.crew_thread_bots(" ");
    assert!(matches!(r, Err(CoreError::Invalid(_))));
    assert!(core.kernel.observations().is_empty());

    let untrust = |_: &ThreadBotsReader<'_>, _: CallCancel<'_>| Err(CoreError::FolderUntrusted);
    core.kernel = reg_with(|b| register_kernel_with_loader(b, untrust).unwrap());
    let r = core.crew_thread_bots(&tid);
    assert!(matches!(r, Err(CoreError::FolderUntrusted)));
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Refused);

    let missing =
        |_: &ThreadBotsReader<'_>, _: CallCancel<'_>| Err(CoreError::NotFound("thread".into()));
    core.kernel = reg_with(|b| register_kernel_with_loader(b, missing).unwrap());
    let r = core.crew_thread_bots(&tid);
    assert!(matches!(r, Err(CoreError::NotFound(_))));
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Refused);
}

#[tokio::test]
async fn cancellation_failure_and_shutdown_drain_fall_back() {
    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let tid = seed(&core, &dir);
    let expected = sorted(core.persisted_channel_bots_original(&tid));

    let reader = ThreadBotsReader::for_thread(&core.store, &tid).unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    let direct = load_persisted_channel_bots(&reader, CallCancel::from_token(&cancel));
    assert!(matches!(direct, Err(CoreError::Internal(_))));
    let opts = CallOptions {
        cancel: Some(&cancel),
        deadline: None,
    };
    let res = core
        .kernel
        .invoke_with::<ThreadBotsReadQuery>(reader, (), opts);
    assert!(matches!(res, Err(KernelError::Cancelled { .. })));

    let fail =
        |_: &ThreadBotsReader<'_>, _: CallCancel<'_>| Err(CoreError::Internal("boom".into()));
    core.kernel = reg_with(|b| register_kernel_with_loader(b, fail).unwrap());
    assert_eq!(sorted(core.persisted_channel_bots(&tid).unwrap()), expected);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Failed);

    struct Blocking(Arc<Mutex<mpsc::Sender<()>>>, Arc<Mutex<mpsc::Receiver<()>>>);
    impl QueryHandler<ThreadBotsReadQuery> for Blocking {
        fn read(&self, call: Call<'_, ThreadBotsReadQuery>) -> Result<Vec<DelegatedBotSummary>> {
            let _ = self.0.lock().unwrap().send(());
            while !call.cancel.is_cancelled() {
                let _ = self.1.lock().unwrap().try_recv();
                thread::yield_now();
            }
            Ok(vec![])
        }
    }
    let ((etx, erx), (rtx, rrx)) = (mpsc::channel(), mpsc::channel());
    let (entered, release) = (Arc::new(Mutex::new(etx)), Arc::new(Mutex::new(rrx)));
    core.kernel = reg_with(|b| {
        b.register_query::<ThreadBotsReadQuery>(THREAD_BOTS_PLUGIN, move |_| {
            let h = Blocking(Arc::clone(&entered), Arc::clone(&release));
            Ok(Box::new(h) as Box<dyn QueryHandler<ThreadBotsReadQuery>>)
        })
        .unwrap();
    });
    let core = Arc::new(core);
    let worker = {
        let (core, tid) = (Arc::clone(&core), tid.clone());
        thread::spawn(move || core.persisted_channel_bots(&tid))
    };
    erx.recv_timeout(Duration::from_secs(10)).unwrap();
    core.shutdown().await;
    let _ = rtx.send(());
    assert_eq!(sorted(worker.join().unwrap().unwrap()), expected);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Cancelled);
    assert_eq!(avail(&core), AvailabilityState::Stopped);
    assert_eq!(sorted(core.persisted_channel_bots(&tid).unwrap()), expected);
}
