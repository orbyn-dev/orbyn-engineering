//! Parity, consent/revocation, refusal propagation, cancellation, shutdown drain, and
//! independent rollback tests for `issues.thread_state.read.v1` and
//! `issues.tracker_status.adapter.v1`.

use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use orbyn_contracts::{IssueKey, IssueRef, LinkSuggestionKind, TrackerKind as Tk};

use super::kernel::*;
use crate::app::{Core, CoreConfig};
use crate::credentials::{Credentials, MemoryBackend};
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, Call, CallOptions, CancelToken, KernelError, Outcome, QueryHandler,
    RegistryBuilder,
};
use crate::store::TrackerConnection;
use crate::testing::TempDir;

const QK: &str = ISSUES_THREAD_STATE_QUERY_KEY;
const AK: &str = ISSUES_TRACKER_STATUS_ADAPTER_KEY;
type Q = IssuesThreadStateReadQuery;
type H = Box<dyn QueryHandler<Q>>;
fn open_seeded(reads: &[&str], ints: &[&str], issues: bool) -> (Core, TempDir, String) {
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_confine_workers = false;
    cfg.issues = issues;
    cfg.kernel_reads = reads.iter().map(|s| (*s).to_owned()).collect();
    cfg.kernel_integrations = ints.iter().map(|s| (*s).to_owned()).collect();
    let core = Core::open(cfg).unwrap();
    let creds = Credentials::new(Arc::new(MemoryBackend::default()), "test");
    core.issues.set_credentials(creds);
    let path = dir.path().to_string_lossy();
    let p = fixtures::project(&core, &path, "demo", false);
    let seed = fixtures::ThreadSeed::new(&p.id, "t", "claude", &path);
    let t = fixtures::thread(&core, seed);
    let (s, ts) = (&core.store, "2026-11-01T00:00:00Z");
    let key: IssueKey =
        serde_json::from_str(r#"{"tracker":"gitlab","scope":"a/b","key":"42"}"#).unwrap();
    s.watch_issue(&t.id, &key, Some("open"), 2, Some("c2"))
        .unwrap();
    let k = LinkSuggestionKind::Issue;
    s.record_link_suggestion(&t.id, k, "a/b#42", "https://gl.test/42", None, None)
        .unwrap();
    let link: IssueRef = serde_json::from_str(
        r##"{"tracker":"gitlab","scope":"a/b","key":"42","display_key":"#42","title":"Fix","state":{"category":"open","name":"Open"},"labels":[]}"##,
    )
    .unwrap();
    s.put_issue_link(&t.id, &link, ts).unwrap();
    let conn = TrackerConnection {
        tracker: Tk::Gitlab,
        host: Some("https://gl.test".into()),
        scopes: vec!["a/b".into()],
    };
    s.put_tracker(&conn, ts).unwrap();
    (core, dir, t.id)
}

fn same<T: serde::Serialize>(a: T, b: T) {
    assert_eq!(
        serde_json::to_vec(&a).unwrap(),
        serde_json::to_vec(&b).unwrap()
    );
}
fn nf<T>(r: Result<T>) {
    assert!(matches!(r, Err(CoreError::NotFound(_))));
}
fn swap_handler(core: &mut Core, f: impl Fn() -> H + Send + Sync + 'static) {
    let mut b = RegistryBuilder::new();
    b.register_query::<Q>(ISSUES_THREAD_STATE_PLUGIN, move |_| Ok(f()))
        .unwrap();
    core.kernel = b.build().unwrap();
}
#[tokio::test]
async fn parity_default_off_gate_refusal_and_non_scope_fallback() {
    let (legacy, d1, t1) = open_seeded(&[], &[], true);
    let def = CoreConfig::new(d1.path().to_path_buf(), "http://127.0.0.1:1".into());
    assert!(!def.kernel_reads.iter().any(|k| k == QK));
    assert!(!def.kernel_integrations.iter().any(|k| k == AK));
    let (mut core, _d2, t2) = open_seeded(&[QK], &[AK], true);
    for c in [&legacy, &core] {
        c.issues.creds().tracker_save("gitlab", "tok").unwrap();
    }
    let w = core.thread_issue_watches(&t2).unwrap();
    same(w, core.thread_issue_watches_original(&t2).unwrap());
    let s = core.list_link_suggestions(&t2).unwrap();
    same(s, core.list_link_suggestions_original(&t2).unwrap());
    let l = core.issue_links().unwrap();
    same(l, core.issue_links_original().unwrap());
    let tr = core.issue_trackers().await.unwrap();
    same(legacy.issue_trackers().await.unwrap(), tr.clone());
    same(tr, core.issue_trackers_original().await.unwrap());
    assert_eq!(legacy.thread_issue_watches(&t1).unwrap().len(), 1);
    let obs = core.kernel.observations();
    let ok = obs
        .iter()
        .all(|o| o.query_key == QK && o.outcome == Outcome::Ok);
    assert!(legacy.kernel.observations().is_empty() && obs.len() == 3 && ok);
    use TrackerTokenState as Ts;
    let gl = core.store.tracker_connections().unwrap().pop().unwrap();
    let proj = project_tracker_statuses(
        &[
            (Tk::Github, None, Ts::Missing),
            (Tk::Gitlab, Some(&gl), Ts::Missing),
            (Tk::Linear, None, Ts::KeychainUnavailable),
        ],
        false,
    );
    let details: Vec<_> = proj.iter().map(|r| r.detail.as_deref()).collect();
    let expected = [
        Some("gh is not installed"),
        Some("No token is saved"),
        Some("There is no usable keychain here"),
    ];
    assert_eq!(details, expected);
    let (off, _d0, off_tid) = open_seeded(&[QK], &[AK], false);
    nf(off.thread_issue_watches(&off_tid));
    nf(off.issue_links());
    nf(off.issue_trackers().await);
    assert!(off.kernel.observations().is_empty());
    // Link suggestions also serve PRs and stay ungated when CoreConfig::issues == false.
    let off_s = off.list_link_suggestions(&off_tid).unwrap();
    same(off_s, off.list_link_suggestions_original(&off_tid).unwrap());
    assert_eq!(off.kernel.observations().len(), 1);
    let before = core.kernel.observations().len();
    for bad in ["", "bad\nid"] {
        nf(core.thread_issue_watches(bad));
        nf(core.list_link_suggestions(bad));
    }
    assert_eq!(core.kernel.observations().len(), before);
    struct Refusing;
    impl QueryHandler<Q> for Refusing {
        fn read(&self, _c: Call<'_, Q>) -> Result<IssuesThreadState> {
            Err(CoreError::Invalid("refused-by-plugin".into()))
        }
    }
    swap_handler(&mut core, || Box::new(Refusing));
    let err = core.thread_issue_watches(&t2).unwrap_err();
    assert!(matches!(err, CoreError::Invalid(m) if m == "refused-by-plugin"));
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Refused);
}

#[tokio::test]
async fn call_cancel_shutdown_drain_and_independent_rollback() {
    let (mut core, _dir, tid) = open_seeded(&[QK], &[AK], true);
    let tok = CancelToken::new();
    tok.cancel();
    let opts = CallOptions {
        cancel: Some(&tok),
        deadline: None,
    };
    let r = IssuesThreadReader::for_thread(&core.store, &tid).unwrap();
    let res = core
        .kernel
        .invoke_with::<Q>(r, IssuesThreadReadInput::Watches, opts);
    assert!(matches!(res, Err(KernelError::Cancelled { .. })));
    core.integration_registry().force_legacy(AK);
    assert!(!core.kernel_integration_selected(AK) && core.kernel_read_selected(QK));
    let before = core.kernel.observations().len();
    let _ = core.thread_issue_watches(&tid).unwrap();
    assert_eq!(core.kernel.observations().len(), before + 1);
    let (mut c2, _d2, tid2) = open_seeded(&[QK], &[AK], true);
    c2.config.kernel_reads.clear();
    assert!(!c2.kernel_read_selected(QK) && c2.kernel_integration_selected(AK));
    let _ = c2.thread_issue_watches(&tid2).unwrap();
    let _ = c2.issue_trackers().await.unwrap();
    assert!(c2.kernel.observations().is_empty());
    let expected = core.thread_issue_watches_original(&tid).unwrap();
    struct Blocking(Arc<Mutex<mpsc::Sender<()>>>);
    impl QueryHandler<Q> for Blocking {
        fn read(&self, call: Call<'_, Q>) -> Result<IssuesThreadState> {
            let _ = self.0.lock().unwrap().send(());
            while !call.cancel.is_cancelled() {
                thread::yield_now();
            }
            Err(CoreError::Internal("cancelled".into()))
        }
    }
    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Mutex::new(tx));
    swap_handler(&mut core, move || Box::new(Blocking(Arc::clone(&shared))));
    let core = Arc::new(core);
    let (worker, tid_c) = (Arc::clone(&core), tid.clone());
    let handle = thread::spawn(move || worker.thread_issue_watches(&tid_c));
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    core.shutdown().await;
    assert_eq!(handle.join().unwrap().unwrap(), expected);
    let obs = core.kernel.observations();
    assert!(!obs.is_empty() && obs.iter().all(|o| o.outcome == Outcome::Cancelled));
    let state = core.kernel.read_availability::<Q>().state;
    assert_eq!(state, AvailabilityState::Stopped);
    assert!(core.integration_registry().is_shutdown() && !core.kernel_integration_selected(AK));
    assert_eq!(core.thread_issue_watches(&tid).unwrap(), expected);
}
