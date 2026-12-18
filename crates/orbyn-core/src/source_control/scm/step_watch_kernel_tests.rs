//! Parity, zero-write, trust refusal, cancellation, shutdown, and rollback tests for
//! `scm.step_watches.read.v1` and `scm.linked_pulls.read.v1`.

use orbyn_contracts::{PullRequest, StepWatch};
use serde_json::json;
use std::sync::{Arc, Mutex, mpsc};
use std::{thread, time::Duration};

use super::step_watch_kernel::*;
use super::watch_kernel::untrust_secondary_repo_for_test;
use super::watch_kernel_tests::{open_core, seed_watches};
use crate::app::{Core, CoreConfig};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::*;

fn same<T: PartialEq + std::fmt::Debug>(a: Result<T>, b: Result<T>) {
    assert_eq!(a.unwrap(), b.unwrap());
}
fn open_both() -> (Core, crate::testing::TempDir) {
    open_core(&[STEP_WATCHES_QUERY_KEY, LINKED_PULLS_QUERY_KEY])
}
fn seed(core: &Core, dir: &crate::testing::TempDir) -> (String, String, String) {
    let (pid, other, tid, _plain) = seed_watches(core, dir);
    let (s, now) = (&core.store, crate::util::now());
    let card = |id: &str, rid: &str, num: u32, ny: bool| -> StepWatch {
        serde_json::from_value(json!({
            "id": id, "thread_id": tid, "project_id": pid, "repo_id": rid, "number": num,
            "device": "dev", "created_at": now, "updated_at": now, "active": true, "needs_you": ny,
            "status": if ny { "failing" } else { "waiting" }, "coverage": "current", "checks": []
        }))
        .unwrap()
    };
    let pr = |num: u64, title: &str| -> PullRequest {
        serde_json::from_value(json!({
            "number": num, "title": title, "url": format!("https://github.com/o/r/pull/{num}"),
            "state": "open", "head": "f", "base": "main", "draft": false, "labels": []
        }))
        .unwrap()
    };
    s.link_pull(&tid, &pid, &pr(111, "P")).unwrap();
    s.link_pull(&tid, &other, &pr(222, "S")).unwrap();
    let c1 = card("sw-1", &pid, 111, true);
    let c2 = card("sw-2", &other, 222, false);
    s.begin_step_watch(c1, "g:o/m").unwrap();
    s.begin_step_watch(c2, "g:o/o").unwrap();
    (pid, other, tid)
}
#[tokio::test]
async fn parity_paused_non_scope_ids_and_zero_write_reader() {
    let dir = crate::testing::TempDir::new();
    let def = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    assert!(!def.kernel_reads.contains(&STEP_WATCHES_QUERY_KEY.into()));
    assert!(!def.kernel_reads.contains(&LINKED_PULLS_QUERY_KEY.into()));
    let (c, dir) = open_both();
    let (p, o, t) = seed(&c, &dir);
    let sw_r = StepWatchReader::for_project(&c.store, &p).unwrap();
    let sw_i = (StepWatchFilter::Project(p.clone()), true);
    let ro = c.kernel.invoke::<StepWatchQuery>(sw_r, sw_i).unwrap();
    assert!(ro.is_empty());
    let a = c.project_step_watches(&p);
    same(a, c.project_step_watches_original(&p));
    let a = c.thread_step_watches(&t);
    same(a, c.thread_step_watches_original(&t));
    crate::in_repo(Some(o.clone()), async {
        let a = c.thread_step_watches(&t);
        same(a, c.thread_step_watches_original(&t));
    })
    .await;
    same(c.step_needs_you(), c.step_needs_you_original());
    same(c.linked_pulls(&t, &p), c.linked_pulls_original(&t, &p));
    same(c.linked_pulls(&t, &o), c.linked_pulls_original(&t, &o));
    let nf = |r: Result<Vec<StepWatch>>| assert!(matches!(r, Err(CoreError::NotFound(_))));
    for bad in ["", "bad\nid"] {
        nf(c.project_step_watches(bad));
        nf(c.thread_step_watches(bad));
        same(c.linked_pulls(bad, &p), c.linked_pulls_original(bad, &p));
    }
    let off = [("poll_pull_requests".into(), json!(false))].into();
    c.set_preferences(None, &off).unwrap();
    let paused = c.project_step_watches(&p).unwrap();
    assert!(!paused.is_empty() && paused.iter().all(|x| x.coverage == "paused"));
    assert_eq!(paused, c.project_step_watches_original(&p).unwrap());
}
#[tokio::test]
async fn untrusted_parity_refusal_and_direct_call_cancel() {
    let (c, dir) = open_both();
    let (p, o, t) = seed(&c, &dir);
    fn untrusted<T>(r: Result<T>) {
        assert!(matches!(r, Err(CoreError::RepoUntrusted(_))));
    }
    fn refused<T>(r: std::result::Result<T, KernelError>) {
        let ok = matches!(r, Err(KernelError::Refused(CoreError::RepoUntrusted(_))));
        assert!(ok);
    }
    untrust_secondary_repo_for_test(&c.store, &o);
    untrusted(c.linked_pulls(&t, &o));
    untrusted(c.linked_pulls_original(&t, &o));
    crate::in_repo(Some(o.clone()), async {
        untrusted(c.thread_step_watches(&t));
        untrusted(c.thread_step_watches_original(&t));
    })
    .await;
    let sw_r = StepWatchReader::for_project(&c.store, &p).unwrap();
    let f = StepWatchFilter::Thread(p.clone(), t.clone(), o.clone());
    refused(c.kernel.invoke::<StepWatchQuery>(sw_r, (f, true)));
    let lp_r = LinkedPullsReader::for_thread(&c.store, &t).unwrap();
    let lp_i = (p.clone(), o.clone());
    refused(c.kernel.invoke::<LinkedPullsQuery>(lp_r, lp_i));
    let tok = CancelToken::new();
    tok.cancel();
    let opts = CallOptions {
        cancel: Some(&tok),
        deadline: None,
    };
    let sw_r = StepWatchReader::for_project(&c.store, &p).unwrap();
    let sw_i = (StepWatchFilter::Project(p.clone()), true);
    let r1 = c.kernel.invoke_with::<StepWatchQuery>(sw_r, sw_i, opts);
    assert!(matches!(r1, Err(KernelError::Cancelled { .. })));
    let lp_r = LinkedPullsReader::for_thread(&c.store, &t).unwrap();
    let lp_i = (p.clone(), p.clone());
    let r2 = c.kernel.invoke_with::<LinkedPullsQuery>(lp_r, lp_i, opts);
    assert!(matches!(r2, Err(KernelError::Cancelled { .. })));
    c.store.untrust_project_for_test(&p);
    assert!(c.project_step_watches(&p).unwrap().is_empty());
    assert!(c.project_step_watches_original(&p).unwrap().is_empty());
    assert!(c.thread_step_watches(&t).unwrap().is_empty());
    same(c.linked_pulls(&t, &p), c.linked_pulls_original(&t, &p));
    c.shutdown().await;
    assert!(c.project_step_watches(&p).unwrap().is_empty());
    untrusted(c.linked_pulls(&t, &o));
    crate::in_repo(Some(o), async { untrusted(c.thread_step_watches(&t)) }).await;
}
#[tokio::test]
async fn shutdown_drain_and_independent_rollback() {
    let (mut c, dir) = open_both();
    let (p, _o, t) = seed(&c, &dir);
    c.config.kernel_reads = vec![LINKED_PULLS_QUERY_KEY.into()];
    c.project_step_watches(&p).unwrap();
    c.linked_pulls(&t, &p).unwrap();
    let obs = c.kernel.observations();
    assert_eq!((obs.len(), obs[0].query_key), (1, LINKED_PULLS_QUERY_KEY));
    c.config.kernel_reads = vec![STEP_WATCHES_QUERY_KEY.into()];
    c.linked_pulls(&t, &p).unwrap();
    c.project_step_watches(&p).unwrap();
    let obs = c.kernel.observations();
    assert_eq!((obs.len(), obs[1].query_key), (2, STEP_WATCHES_QUERY_KEY));
    c.config.kernel_reads = vec![STEP_WATCHES_QUERY_KEY.into(), LINKED_PULLS_QUERY_KEY.into()];
    let exp_sw = c.project_step_watches_original(&p).unwrap();
    let exp_lp = c.linked_pulls_original(&t, &p).unwrap();
    struct Block(Arc<Mutex<mpsc::Sender<()>>>);
    fn wait(tx: &Mutex<mpsc::Sender<()>>, c: CallCancel<'_>) {
        let _ = tx.lock().unwrap().send(());
        while !c.is_cancelled() {
            thread::yield_now();
        }
    }
    impl QueryHandler<StepWatchQuery> for Block {
        fn read(&self, call: Call<'_, StepWatchQuery>) -> Result<Vec<StepWatch>> {
            wait(&self.0, call.cancel);
            Ok(vec![])
        }
    }
    impl QueryHandler<LinkedPullsQuery> for Block {
        fn read(&self, call: Call<'_, LinkedPullsQuery>) -> Result<Vec<PullRequest>> {
            wait(&self.0, call.cancel);
            Ok(vec![])
        }
    }
    let (tx, rx) = mpsc::channel();
    let (e1, e2) = (Arc::new(Mutex::new(tx.clone())), Arc::new(Mutex::new(tx)));
    let mut b = RegistryBuilder::new();
    b.register_query::<StepWatchQuery>(STEP_WATCHES_PLUGIN, move |_| {
        Ok(Box::new(Block(Arc::clone(&e1))) as Box<dyn QueryHandler<StepWatchQuery>>)
    })
    .unwrap();
    b.register_query::<LinkedPullsQuery>(LINKED_PULLS_PLUGIN, move |_| {
        Ok(Box::new(Block(Arc::clone(&e2))) as Box<dyn QueryHandler<LinkedPullsQuery>>)
    })
    .unwrap();
    c.kernel = b.build().unwrap();
    let c = Arc::new(c);
    let (c1, p1, c2, t2, p2) = (c.clone(), p.clone(), c.clone(), t.clone(), p.clone());
    let w1 = thread::spawn(move || c1.project_step_watches(&p1));
    let w2 = thread::spawn(move || c2.linked_pulls(&t2, &p2));
    for _ in 0..2 {
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    c.shutdown().await;
    assert_eq!(w1.join().unwrap().unwrap(), exp_sw);
    assert_eq!(w2.join().unwrap().unwrap(), exp_lp);
    let obs = c.kernel.observations();
    assert!(obs.iter().all(|x| x.outcome == Outcome::Cancelled));
    let s1 = c.kernel.read_availability::<StepWatchQuery>().state;
    let s2 = c.kernel.read_availability::<LinkedPullsQuery>().state;
    let stop = AvailabilityState::Stopped;
    assert_eq!((s1, s2), (stop, stop));
    assert_eq!(c.project_step_watches(&p).unwrap(), exp_sw);
    assert_eq!(c.linked_pulls(&t, &p).unwrap(), exp_lp);
}
