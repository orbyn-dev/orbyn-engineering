//! Consent, interruption, parity and rollback tests for `scm.thread_watches.read.v1`.

use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use orbyn_contracts::{PermissionMode, PullWatch};
use serde_json::json;

use super::watch_kernel::{
    PULL_WATCH_PLUGIN, PullWatchInput, PullWatchQuery, PullWatchReader, QUERY_KEY,
    untrust_secondary_repo_for_test,
};
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::governance::approvals::RunScope;
use crate::plugins::kernel::{
    AvailabilityState, Call, KernelError, Outcome, QueryHandler, RegistryBuilder, ScopeKind,
};
use crate::store::{project_repos::RepoRecord, thread_repos::ThreadRepoRecord};
use crate::tools::mcp::McpBinding;

pub(super) fn open_core(reads: &[&str]) -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.multi_repo = true;
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = reads.iter().map(|k| (*k).to_owned()).collect();
    (Core::open(cfg).unwrap(), dir)
}

pub(super) fn seed_watches(
    core: &Core,
    dir: &crate::testing::TempDir,
) -> (String, String, String, String) {
    let (main_path, other_path) = (dir.path().join("main"), dir.path().join("other"));
    let project_id = fixtures::project(core, &main_path.to_string_lossy(), "WatchProj", true).id;
    core.store.trust_project(&project_id, "test").unwrap();
    let other_id = "repo-secondary".to_owned();
    let now = crate::util::now();
    let repo = RepoRecord {
        id: other_id.clone(),
        project_id: project_id.clone(),
        name: "other".into(),
        path: other_path.to_string_lossy().into_owned(),
        trusted: true,
        is_git: true,
        managed: false,
        clone_state: None,
        clone_message: None,
    };
    core.store.repo_insert(&repo, &now).unwrap();
    let seed = |title, cwd: &std::path::Path| {
        let path = cwd.to_string_lossy();
        let s = fixtures::ThreadSeed::new(&project_id, title, "codex", &path);
        fixtures::thread(core, s).id
    };
    let (multi, plain) = (seed("Multi", dir.path()), seed("Plain", &main_path));
    let pairs = [
        (&project_id, "main", &main_path),
        (&other_id, "other", &other_path),
    ];
    for (pos, (rid, name, path)) in pairs.into_iter().enumerate() {
        let rec = ThreadRepoRecord {
            thread_id: multi.clone(),
            repo_id: rid.clone(),
            position: pos as u32,
            name: name.into(),
            branch: "main".into(),
            base_branch: Some("main".into()),
            worktree_path: path.to_string_lossy().into_owned(),
        };
        core.store.thread_repo_insert(&rec, &now).unwrap();
    }
    core.store.watch_pull(&multi, &project_id, 11).unwrap();
    core.store.watch_pull(&multi, &other_id, 22).unwrap();
    core.store.watch_pull(&plain, &project_id, 33).unwrap();
    (project_id, other_id, multi, plain)
}

#[tokio::test]
async fn parity_across_primary_secondary_plain_and_mcp_pull_list() {
    let (mut core, dir) = open_core(&[QUERY_KEY]);
    let (project_id, other_id, multi, plain) = seed_watches(&core, &dir);
    let cases = [
        (&multi, None),
        (&multi, Some(other_id.clone())),
        (&plain, None),
    ];
    for (tid, scope) in cases {
        let orig = crate::in_repo(scope.clone(), async { core.thread_watches_original(tid) })
            .await
            .unwrap();
        let reg = crate::in_repo(scope, async { core.thread_watches(tid) })
            .await
            .unwrap();
        let (a, b) = (serde_json::to_vec(&reg), serde_json::to_vec(&orig));
        assert_eq!(a.unwrap(), b.unwrap());
    }
    let obs = core.kernel.observations();
    assert_eq!(obs.len(), 3);
    assert!(obs.iter().all(|o| o.plugin_id == "orbyn.scm.thread-watches"
        && o.query_key == QUERY_KEY
        && o.scope == ScopeKind::Thread
        && o.outcome == Outcome::Ok));

    let binding = McpBinding {
        scope: RunScope {
            run_id: "run-1".into(),
            thread_id: plain,
            project_id,
            engine: "codex".into(),
            family: "codex".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        },
        permission_prompt: false,
        skills: vec![],
    };
    let args = json!({});
    let mcp_reg = core
        .call_orbyn_tool(&binding, "orbyn_pull_list", &args)
        .await
        .unwrap();
    core.config.kernel_reads.clear();
    let mcp_leg = core
        .call_orbyn_tool(&binding, "orbyn_pull_list", &args)
        .await
        .unwrap();
    let (a, b) = (serde_json::to_vec(&mcp_reg), serde_json::to_vec(&mcp_leg));
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(core.kernel.observations().len(), 4);
}

#[tokio::test]
async fn opt_in_default_missing_thread_and_untrusted_secondary_repo_refusal() {
    let dir = crate::testing::TempDir::new();
    let default_cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    assert!(!default_cfg.kernel_reads.iter().any(|k| k == QUERY_KEY));
    let (mut core, dir) = open_core(&[QUERY_KEY]);
    let (project_id, other_id, multi, _plain) = seed_watches(&core, &dir);
    let missing = core.thread_watches("missing-thread");
    assert!(matches!(missing, Err(CoreError::NotFound(_))));
    let bad_scope = Some("no-such-repo".into());
    let bad = crate::in_repo(bad_scope, async { core.thread_watches(&multi) }).await;
    assert!(matches!(bad, Err(CoreError::NotFound(_))));
    untrust_secondary_repo_for_test(&core.store, &other_id);
    let sec = Some(other_id.clone());
    let pre = crate::in_repo(sec, async { core.thread_watches(&multi) }).await;
    assert!(matches!(pre, Err(CoreError::RepoUntrusted(_))));
    assert!(core.kernel.observations().is_empty());
    let reader = PullWatchReader::for_thread(&core.store, &multi).unwrap();
    let input = PullWatchInput {
        project_id,
        repo_id: other_id.clone(),
    };
    let mid = core.kernel.invoke::<PullWatchQuery>(reader, input);
    assert!(matches!(
        mid,
        Err(KernelError::Refused(CoreError::RepoUntrusted(_)))
    ));
    let last = core.kernel.observations().pop().unwrap();
    assert_eq!(last.outcome, Outcome::Refused);
    core.store.repo_trust(&other_id).unwrap();
    struct RefusingHandler;
    impl QueryHandler<PullWatchQuery> for RefusingHandler {
        fn read(&self, _call: Call<'_, PullWatchQuery>) -> Result<Vec<PullWatch>> {
            Err(CoreError::RepoUntrusted("revoked mid-query".into()))
        }
    }
    let mut b = RegistryBuilder::new();
    b.register_query::<PullWatchQuery>(PULL_WATCH_PLUGIN, |_| {
        Ok(Box::new(RefusingHandler) as Box<dyn QueryHandler<PullWatchQuery>>)
    })
    .unwrap();
    core.kernel = b.build().unwrap();
    let refused = crate::in_repo(Some(other_id), async { core.thread_watches(&multi) }).await;
    assert!(matches!(refused, Err(CoreError::RepoUntrusted(_))));
    let last = core.kernel.observations().pop().unwrap();
    assert_eq!(last.outcome, Outcome::Refused);
}

#[tokio::test]
async fn cancel_token_and_shutdown_fall_back_safely_without_spawning() {
    let (mut core, dir) = open_core(&[QUERY_KEY]);
    let (_project_id, _other_id, _multi, plain) = seed_watches(&core, &dir);
    let expected = core.thread_watches_original(&plain).unwrap();

    struct BlockingHandler(Arc<Mutex<mpsc::Sender<()>>>, Arc<Mutex<mpsc::Receiver<()>>>);
    impl QueryHandler<PullWatchQuery> for BlockingHandler {
        fn read(&self, call: Call<'_, PullWatchQuery>) -> Result<Vec<PullWatch>> {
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
    let mut b = RegistryBuilder::new();
    b.register_query::<PullWatchQuery>(PULL_WATCH_PLUGIN, move |_| {
        let h = BlockingHandler(Arc::clone(&entered), Arc::clone(&release));
        Ok(Box::new(h) as Box<dyn QueryHandler<PullWatchQuery>>)
    })
    .unwrap();
    core.kernel = b.build().unwrap();

    let core = Arc::new(core);
    let worker = {
        let (core, tid) = (Arc::clone(&core), plain.clone());
        thread::spawn(move || core.thread_watches(&tid))
    };
    erx.recv_timeout(Duration::from_secs(10)).unwrap();
    core.shutdown().await;
    let _ = rtx.send(());
    assert_eq!(worker.join().unwrap().unwrap(), expected);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Cancelled);
    let avail = core.kernel.read_availability::<PullWatchQuery>();
    assert_eq!(avail.state, AvailabilityState::Stopped);
    assert_eq!(core.thread_watches(&plain).unwrap(), expected);
}
