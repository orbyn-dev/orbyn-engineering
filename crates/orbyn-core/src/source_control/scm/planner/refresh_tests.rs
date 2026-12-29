use super::*;
use crate::source_control::forge::with_crew_fixture;
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
    time::Duration,
};

fn fixture<F, Fut>(test: F)
where
    F: FnOnce(Arc<Core>, String, Arc<AtomicUsize>) -> Fut,
    Fut: Future<Output = ()>,
{
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // Scope the fixture over the runtime so the shared cache task sees it too.
    let scoped = with_crew_fixture(
        Arc::new(move |_, _, args| {
            assert!(
                args.starts_with(&["pr", "list"])
                    && args.windows(2).any(|a| a == ["--state", "all"])
            );
            if count.fetch_add(1, Ordering::SeqCst) == 1 {
                return Err(crate::CoreError::Invalid("offline".into()));
            }
            Ok(json!([{"number":251,"state":"MERGED","title":"Cards","url":"https://github.com/org/app/pull/251","updatedAt":"2026-12-29T15:20:00Z","mergedAt":"2026-12-29T15:20:00Z"}]).to_string())
        }),
        async move {
            runtime.block_on(async move {
                let dir = crate::testing::TempDir::new();
                let mut config =
                    crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
                config.engines.lookup_latest = false;
                let core = Arc::new(Core::open(config).unwrap());
                let repo = dir.path().join("repo");
                std::fs::create_dir_all(&repo).unwrap();
                orbyn_util::testing::run_git(&repo, &["init", "-q"]);
                orbyn_util::testing::run_git(
                    &repo,
                    &["remote", "add", "origin", "https://github.com/org/app.git"],
                );
                let project = core
                    .store
                    .add_project(crate::store::NewProject {
                        path: &repo.to_string_lossy(),
                        name: "app",
                        is_git: true,
                        managed: false,
                        scratch: false,
                    })
                    .unwrap();
                core.store.trust_project(&project.id, "test").unwrap();
                core.issue_planner().unwrap();
                test(core, project.id, calls).await;
            })
        },
    );
    assert!(matches!(
        std::pin::pin!(scoped).poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(())
    ));
}

async fn settle(core: &Core) {
    tokio::task::yield_now().await;
    core.scm_reads.list.settle().await;
    tokio::task::yield_now().await;
    core.scm_reads.list.age_all(Duration::from_secs(61));
}

#[test]
fn first_poll_returns_before_merge_and_ten_polls_share_one_read() {
    fixture(|core, _, calls| async move {
        assert!(core.planner_progress(None).unwrap().items.is_empty());
        settle(&core).await;
        for _ in 0..10 {
            let rows = core.planner_progress(None).unwrap().items;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].state, "merged");
            settle(&core).await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    })
}

#[test]
fn failed_project_keeps_rows_and_waits_five_minutes() {
    fixture(|core, _, calls| async move {
        core.planner_progress(None).unwrap();
        settle(&core).await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(300)).await;
        tokio::time::resume();
        core.planner_progress(None).unwrap();
        settle(&core).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(core.planner_progress(None).unwrap().items.len(), 1);
        settle(&core).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    })
}

#[test]
fn untrusted_projects_disappear_immediately() {
    fixture(|core, id, _| async move {
        core.planner_progress(None).unwrap();
        settle(&core).await;
        assert_eq!(core.planner_progress(None).unwrap().items.len(), 1);
        core.store.untrust_project_for_test(&id);
        assert!(core.planner_progress(None).unwrap().items.is_empty());
        settle(&core).await;
    })
}

#[test]
fn revoke_during_read_cannot_restore_kept_rows() {
    fixture(|core, _, calls| async move {
        core.planner_progress(None).unwrap();
        tokio::task::yield_now().await;
        core.revoke_planner().unwrap();
        settle(&core).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        core.issue_planner().unwrap();
        assert!(core.planner_progress(None).unwrap().items.is_empty());
        settle(&core).await;
    })
}

#[test]
fn changing_disabled_hosts_filters_now_and_refreshes_without_waiting() {
    fixture(|core, _, calls| async move {
        core.planner_progress(None).unwrap();
        settle(&core).await;
        assert_eq!(core.planner_progress(None).unwrap().items.len(), 1);
        for hosts in [json!(["github"]), json!([])] {
            core.set_preferences(
                None,
                &std::collections::BTreeMap::from([(
                    "disabled_source_control_hosts".into(),
                    hosts,
                )]),
            )
            .unwrap();
            assert!(core.planner_progress(None).unwrap().items.is_empty());
            settle(&core).await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    })
}

#[test]
fn replacing_grant_drops_rows_and_refreshes() {
    fixture(|core, _, calls| async move {
        core.planner_progress(None).unwrap();
        settle(&core).await;
        assert_eq!(core.planner_progress(None).unwrap().items.len(), 1);
        core.issue_planner().unwrap();
        assert!(core.planner_progress(None).unwrap().items.is_empty());
        settle(&core).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    })
}

#[test]
fn repository_name_can_contain_the_token_prefix() {
    let pull=serde_json::from_value(json!({"number":1,"state":"open","title":"Cards","url":"https://github.com/org/orbyn_planner_tools/pull/1","updated_at":"2026-12-29T15:20:00Z","head":"a","base":"b"})).unwrap();
    assert!(pull_item("p".into(), pull).is_some());
}
