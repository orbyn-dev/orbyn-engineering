use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{
    ConnectTracker, IssueActor, IssueComment, IssueDetail, IssueKey, IssueState,
    IssueStateCategory, IssueSummary, TrackerKind, UpdateThread,
};

use super::*;
use crate::app::CoreConfig;
use crate::credentials::{Credentials, MemoryBackend};
use crate::issues::{IssueQuery, IssueSource, ScopeList};
use crate::store::{Admission, NewProject, NewThread};
use crate::testing::TempDir;

struct FakeIssueSource {
    response: Mutex<Result<IssueDetail>>,
}

impl FakeIssueSource {
    fn new(detail: IssueDetail) -> Self {
        Self {
            response: Mutex::new(Ok(detail)),
        }
    }

    fn set_detail(&self, detail: IssueDetail) {
        *self.response.lock().unwrap() = Ok(detail);
    }

    fn set_error(&self, message: &str) {
        *self.response.lock().unwrap() = Err(CoreError::TrackerUnavailable(message.into()));
    }
}

#[async_trait]
impl IssueSource for FakeIssueSource {
    async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        Ok(ScopeList {
            issues: Vec::new(),
            counts: None,
            next: None,
        })
    }

    async fn get(&self, _scope: &str, _key: &str) -> Result<IssueDetail> {
        let guard = self.response.lock().unwrap();
        match &*guard {
            Ok(detail) => Ok(detail.clone()),
            Err(err) => Err(CoreError::TrackerUnavailable(err.to_string())),
        }
    }
}

fn sample_key() -> IssueKey {
    IssueKey {
        tracker: TrackerKind::Gitlab,
        scope: "acme/app".into(),
        key: "42".into(),
    }
}

fn sample_detail(category: IssueStateCategory, comments: Vec<IssueComment>) -> IssueDetail {
    let name = match category {
        IssueStateCategory::Open => "Open",
        IssueStateCategory::Closed => "Closed",
    };
    IssueDetail {
        summary: IssueSummary {
            tracker: TrackerKind::Gitlab,
            scope: "acme/app".into(),
            key: "42".into(),
            display_key: "#42".into(),
            title: "Fix bug".into(),
            url: "https://gitlab.example.test/acme/app/-/issues/42".into(),
            author: Some(IssueActor {
                login: "alice".into(),
            }),
            state: IssueState {
                category,
                name: name.into(),
                close_reason: None,
            },
            created_at: "2026-11-01T00:00:00Z".into(),
            updated_at: "2026-11-01T00:00:00Z".into(),
            closed_at: None,
            assignees: Vec::new(),
            labels: Vec::new(),
            comment_count: comments.len() as u32,
        },
        body: "Details".into(),
        comments,
        activity: Vec::new(),
        linked_pull_requests: Vec::new(),
        linked_threads: Vec::new(),
        reactions: None,
        states: None,
    }
}

fn comment(id: &str, author: &str) -> IssueComment {
    IssueComment {
        id: id.into(),
        author: Some(IssueActor {
            login: author.into(),
        }),
        body: format!("Comment {id}"),
        created_at: "2026-11-01T01:00:00Z".into(),
    }
}

async fn test_world(
    source: Arc<FakeIssueSource>,
    hold_run: bool,
) -> (TempDir, Core, String, String) {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.issues = true;
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.issues
        .set_credentials(Credentials::new(Arc::new(MemoryBackend::default()), "test"));
    core.issues.set_source(TrackerKind::Gitlab, source);
    core.connect_issue_tracker(
        TrackerKind::Gitlab,
        ConnectTracker {
            host: Some("https://gitlab.example.test".into()),
            scope: Some("acme/app".into()),
            token: Some("glpat-test-token".into()),
        },
    )
    .await
    .unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: &dir.path().to_string_lossy(),
            name: "demo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Watch test".into(),
            engine: "claude".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    if hold_run {
        core.store
            .admit_run(Admission {
                thread_id: &thread.id,
                prompt: "hold",
                actor: "test",
            })
            .unwrap();
    }
    (dir, core, project.id, thread.id)
}

#[tokio::test]
async fn rejects_settled_archived_and_subagent_threads() {
    let source = Arc::new(FakeIssueSource::new(sample_detail(
        IssueStateCategory::Open,
        vec![],
    )));
    let (dir, core, project_id, thread_id) = test_world(source, false).await;
    let key = sample_key();

    // Archived thread is rejected.
    core.store
        .update_thread(
            &thread_id,
            &UpdateThread {
                archived: Some(true),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
    let err = core.watch_issue(&thread_id, &key).await.unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    // Unarchive, then settle.
    core.store
        .update_thread(
            &thread_id,
            &UpdateThread {
                archived: Some(false),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
    core.store
        .update_thread(
            &thread_id,
            &UpdateThread {
                settled: Some(true),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
    let err = core.watch_issue(&thread_id, &key).await.unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    // Subagent thread is rejected.
    let child = core
        .store
        .create_thread(NewThread {
            project_id,
            title: "Subagent".into(),
            engine: "claude".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(thread_id),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let err = core.watch_issue(&child.id, &key).await.unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));
}

#[tokio::test]
async fn comment_wake_and_viewer_filter() {
    let source = Arc::new(FakeIssueSource::new(sample_detail(
        IssueStateCategory::Open,
        vec![comment("c1", "alice")],
    )));
    let (_dir, core, _project_id, thread_id) = test_world(source.clone(), true).await;
    let key = sample_key();

    let watch = core.watch_issue(&thread_id, &key).await.unwrap();
    assert_eq!(watch.last_state.as_deref(), Some("open"));
    assert_eq!(watch.last_comment_count, 1);

    // First poll with no changes does not wake.
    core.watch_issues().await;
    assert!(core.store.list_queue(&thread_id).unwrap().is_empty());

    // Viewer's own comment is ignored when viewer matches.
    source.set_detail(sample_detail(
        IssueStateCategory::Open,
        vec![comment("c1", "alice"), comment("c2", "me")],
    ));
    let row = core
        .store
        .issue_watches(Some(&thread_id))
        .unwrap()
        .pop()
        .unwrap();
    core.check_issue_watch(&row, Some("me")).await.unwrap();
    assert!(core.store.list_queue(&thread_id).unwrap().is_empty());

    // Another user's comment wakes the thread.
    source.set_detail(sample_detail(
        IssueStateCategory::Open,
        vec![
            comment("c1", "alice"),
            comment("c2", "me"),
            comment("c3", "bob"),
        ],
    ));
    core.watch_issues().await;
    let queued = core.store.list_queue(&thread_id).unwrap();
    assert_eq!(queued.len(), 1);
    assert!(queued[0].prompt.contains("1 new comment(s)"));
    assert!(queued[0].prompt.contains("#42"));
}

#[tokio::test]
async fn state_change_wakes_once_and_auto_unwatches_on_close() {
    let source = Arc::new(FakeIssueSource::new(sample_detail(
        IssueStateCategory::Open,
        vec![],
    )));
    let (_dir, core, _project_id, thread_id) = test_world(source.clone(), true).await;
    let key = sample_key();

    core.link_issue(&thread_id, &key).await.unwrap();
    core.watch_issue(&thread_id, &key).await.unwrap();

    source.set_detail(sample_detail(IssueStateCategory::Closed, vec![]));
    core.watch_issues().await;

    let queued = core.store.list_queue(&thread_id).unwrap();
    assert_eq!(queued.len(), 1);
    assert!(
        queued[0]
            .prompt
            .contains("State changed from open to closed")
    );
    assert!(core.thread_issue_watches(&thread_id).unwrap().is_empty());

    // Cached link snapshot was refreshed to Closed.
    let links = core.issue_links().unwrap();
    assert_eq!(
        links[&thread_id][0].state.category,
        IssueStateCategory::Closed
    );
}

#[tokio::test]
async fn failure_cap_unwatches_after_max_failures() {
    let source = Arc::new(FakeIssueSource::new(sample_detail(
        IssueStateCategory::Open,
        vec![],
    )));
    let (_dir, core, _project_id, thread_id) = test_world(source.clone(), true).await;
    let key = sample_key();

    core.watch_issue(&thread_id, &key).await.unwrap();
    source.set_error("upstream down");

    for attempt in 1..MAX_WATCH_FAILURES {
        core.watch_issues().await;
        let watches = core.thread_issue_watches(&thread_id).unwrap();
        assert_eq!(watches.len(), 1);
        assert_eq!(watches[0].failures, attempt);
    }

    // The 8th failure removes the watch without waking.
    core.watch_issues().await;
    assert!(core.thread_issue_watches(&thread_id).unwrap().is_empty());
    assert!(core.store.list_queue(&thread_id).unwrap().is_empty());
}

#[tokio::test]
async fn comment_wake_cap_unwatches_after_max_comment_wakes() {
    let source = Arc::new(FakeIssueSource::new(sample_detail(
        IssueStateCategory::Open,
        vec![],
    )));
    let (_dir, core, _project_id, thread_id) = test_world(source.clone(), true).await;
    let key = sample_key();

    core.watch_issue(&thread_id, &key).await.unwrap();
    let mut comments = Vec::new();
    for i in 1..=MAX_COMMENT_WAKES {
        comments.push(comment(&format!("c{i}"), "bob"));
        source.set_detail(sample_detail(IssueStateCategory::Open, comments.clone()));
        core.watch_issues().await;
    }
    assert!(core.thread_issue_watches(&thread_id).unwrap().is_empty());
    assert_eq!(
        core.store.list_queue(&thread_id).unwrap().len(),
        MAX_COMMENT_WAKES as usize
    );
}

#[tokio::test]
async fn unlink_issue_removes_active_issue_watch() {
    let source = Arc::new(FakeIssueSource::new(sample_detail(
        IssueStateCategory::Open,
        vec![],
    )));
    let (_dir, core, _project_id, thread_id) = test_world(source, true).await;
    let key = sample_key();

    core.link_issue(&thread_id, &key).await.unwrap();
    core.watch_issue(&thread_id, &key).await.unwrap();
    assert_eq!(core.thread_issue_watches(&thread_id).unwrap().len(), 1);

    core.unlink_issue(&thread_id, &key).unwrap();
    assert!(core.thread_issue_watches(&thread_id).unwrap().is_empty());
}
