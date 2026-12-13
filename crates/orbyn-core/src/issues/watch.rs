//! Watching linked issues for news: polling, state/comment detection, and wake caps (#3259).

use orbyn_contracts::{
    IssueDetail, IssueKey, IssueStateCategory, IssueSummary, IssueWatch, LinkSuggestionKind,
    ThreadLinkSuggestion,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{IssueWatchRow, IssueWatchUpdate};
use crate::util::now;

/// Watching ends after this many wakes in a row that bring only comments.
pub(crate) const MAX_COMMENT_WAKES: u32 = 10;

/// Watching ends after this many failed reads in a row.
pub(crate) const MAX_WATCH_FAILURES: u32 = 8;

fn state_category_str(category: IssueStateCategory) -> &'static str {
    match category {
        IssueStateCategory::Open => "open",
        IssueStateCategory::Closed => "closed",
    }
}

impl Core {
    /// Starts watching an issue for a thread. Rejects settled, archived, and subagent threads.
    /// Seeds initial state/comment cursor from the tracker (or cached link snapshot when offline)
    /// so the first poll never false-wakes.
    pub async fn watch_issue(&self, thread_id: &str, key: &IssueKey) -> Result<IssueWatch> {
        let thread = self.store.thread(thread_id)?;
        let lifecycle = thread.lifecycle.as_ref();
        let parked = lifecycle.is_some_and(|l| l.settled_at.is_some() || l.archived_at.is_some());
        if parked {
            return Err(CoreError::Invalid(
                "Unsettle this thread before watching an issue.".into(),
            ));
        }
        if lifecycle.is_some_and(|l| l.relation.as_deref() == Some("subagent")) {
            return Err(CoreError::Invalid(
                "The thread that delegated this work watches issues.".into(),
            ));
        }
        let (initial_state, initial_comment_count, initial_comment_id) = match self.issue(key).await
        {
            Ok(detail) => {
                let count = detail
                    .summary
                    .comment_count
                    .max(detail.comments.len() as u32);
                let last_id = detail.comments.last().map(|c| c.id.clone());
                (
                    Some(state_category_str(detail.summary.state.category)),
                    count,
                    last_id,
                )
            }
            Err(_) => {
                let cached_state = self
                    .store
                    .issue_links()
                    .ok()
                    .and_then(|mut map| map.remove(thread_id))
                    .and_then(|refs| {
                        refs.into_iter().find(|r| {
                            r.tracker == key.tracker && r.scope == key.scope && r.key == key.key
                        })
                    })
                    .map(|r| state_category_str(r.state.category));
                (cached_state, 0, None)
            }
        };
        self.store.watch_issue(
            thread_id,
            key,
            initial_state,
            initial_comment_count,
            initial_comment_id.as_deref(),
        )
    }

    /// Stops watching an issue for a thread; a missing watch is not an error.
    pub fn unwatch_issue(&self, thread_id: &str, key: &IssueKey) -> Result<()> {
        self.store.thread(thread_id)?;
        self.store.unwatch_issue(thread_id, key)
    }

    /// Lists all active issue watches on a thread.
    pub fn thread_issue_watches(&self, thread_id: &str) -> Result<Vec<IssueWatch>> {
        self.store.thread(thread_id)?;
        Ok(self
            .store
            .issue_watches(Some(thread_id))?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Lists active (undismissed) link suggestions for a thread.
    pub fn list_link_suggestions(&self, thread_id: &str) -> Result<Vec<ThreadLinkSuggestion>> {
        self.store.thread(thread_id)?;
        self.store.list_link_suggestions(thread_id)
    }

    /// Dismisses a link suggestion on a thread so future runs do not re-suggest it.
    pub fn dismiss_link_suggestion(
        &self,
        thread_id: &str,
        kind: LinkSuggestionKind,
        target_key: &str,
    ) -> Result<()> {
        self.store.thread(thread_id)?;
        self.store
            .dismiss_link_suggestion(thread_id, kind, target_key)
    }

    /// Clears any matching link suggestion when an issue is explicitly linked.
    pub(crate) fn clear_issue_link_suggestion(&self, thread_id: &str, summary: &IssueSummary) {
        let canonical = format!("{}#{}", summary.scope, summary.key);
        let _ = self
            .store
            .delete_link_suggestion(thread_id, LinkSuggestionKind::Issue, &canonical);
        for link in crate::conversation::runs::link_scan::extract_forge_links(&summary.url) {
            if link.kind == LinkSuggestionKind::Issue && link.target_key != canonical {
                let _ = self.store.delete_link_suggestion(
                    thread_id,
                    LinkSuggestionKind::Issue,
                    &link.target_key,
                );
            }
        }
    }

    /// One pass of the issue watch loop. A failure waits for the next pass.
    pub async fn watch_issues(&self) {
        let watches = self.store.issue_watches(None).unwrap_or_default();
        for watch in watches {
            if let Err(error) = self.check_issue_watch(&watch, None).await {
                tracing::debug!(%error, "could not check a watched issue");
            }
        }
    }

    /// Reads one watched issue, updates its cursor and cached link snapshot, and wakes the thread
    /// on state changes or new comments (filtering out `viewer`'s own comments when known).
    pub(crate) async fn check_issue_watch(
        &self,
        watch: &IssueWatchRow,
        viewer: Option<&str>,
    ) -> Result<()> {
        let key = IssueKey {
            tracker: watch.tracker,
            scope: watch.scope.clone(),
            key: watch.key.clone(),
        };
        let detail = match self.issue(&key).await {
            Ok(detail) => detail,
            Err(error) => {
                let failures = watch.failures + 1;
                if failures >= MAX_WATCH_FAILURES {
                    self.store.unwatch_issue(&watch.thread_id, &key)?;
                } else {
                    self.store.update_issue_watch(
                        &watch.thread_id,
                        &key,
                        IssueWatchUpdate::failed(failures),
                    )?;
                }
                return Err(error);
            }
        };

        // Keep cached issue link snapshot fresh when the thread links this issue.
        if self
            .store
            .threads_linking(&key)
            .is_ok_and(|threads| threads.iter().any(|id| id == &watch.thread_id))
        {
            let _ = self.store.put_issue_link(
                &watch.thread_id,
                &Self::issue_ref(&detail.summary),
                &now(),
            );
        }

        let now_state = state_category_str(detail.summary.state.category);
        let now_count = detail
            .summary
            .comment_count
            .max(detail.comments.len() as u32);
        let now_last_comment_id = detail.comments.last().map(|c| c.id.clone());

        // If the watch was seeded offline with no initial state, record the baseline without waking.
        let unseeded = watch.last_state.is_none() && watch.last_checked_at.is_none();
        let (news, comments_only) = if unseeded {
            (Vec::new(), false)
        } else {
            diff_issue_watch(watch, &detail, viewer)
        };

        let wakes = if news.is_empty() {
            watch.comment_wakes
        } else if comments_only {
            watch.comment_wakes + 1
        } else {
            0
        };

        self.store.update_issue_watch(
            &watch.thread_id,
            &key,
            IssueWatchUpdate {
                last_state: Some(now_state.to_owned()),
                last_comment_count: Some(now_count),
                last_comment_id: now_last_comment_id,
                last_checked_at: now(),
                failures: 0,
                comment_wakes: Some(wakes),
            },
        )?;

        if !news.is_empty() {
            let prompt = issue_wake_prompt(&detail.summary, &news);
            self.runs.enqueue(&watch.thread_id, &prompt, &[])?;
        }

        if detail.summary.state.category == IssueStateCategory::Closed || wakes >= MAX_COMMENT_WAKES
        {
            self.store.unwatch_issue(&watch.thread_id, &key)?;
        }

        Ok(())
    }
}

/// Computes what changed since `watch`'s last cursor, and whether comments are the only news.
fn diff_issue_watch(
    watch: &IssueWatchRow,
    detail: &IssueDetail,
    viewer: Option<&str>,
) -> (Vec<String>, bool) {
    let mut news = Vec::new();
    let now_state = state_category_str(detail.summary.state.category);
    let state_changed = watch
        .last_state
        .as_deref()
        .is_some_and(|prev| prev != now_state);
    if state_changed {
        let prev = watch.last_state.as_deref().unwrap_or("unknown");
        news.push(format!(
            "- State changed from {prev} to {now_state} ({}).",
            detail.summary.state.name
        ));
    }

    let now_count = detail
        .summary
        .comment_count
        .max(detail.comments.len() as u32);
    let fresh_comments = if !detail.comments.is_empty() {
        let slice = match watch.last_comment_id.as_deref() {
            Some(last_id) => match detail.comments.iter().position(|c| c.id == last_id) {
                Some(idx) => &detail.comments[idx + 1..],
                None if now_count > watch.last_comment_count => {
                    let delta = (now_count - watch.last_comment_count) as usize;
                    let start = detail.comments.len().saturating_sub(delta);
                    &detail.comments[start..]
                }
                None => &[],
            },
            None if now_count > watch.last_comment_count => {
                let delta = (now_count - watch.last_comment_count) as usize;
                let start = detail.comments.len().saturating_sub(delta);
                &detail.comments[start..]
            }
            None => &[],
        };
        slice
            .iter()
            .filter(|comment| {
                viewer.is_none() || comment.author.as_ref().map(|a| a.login.as_str()) != viewer
            })
            .count()
    } else if now_count > watch.last_comment_count {
        (now_count - watch.last_comment_count) as usize
    } else {
        0
    };

    if fresh_comments > 0 {
        news.push(format!("- {fresh_comments} new comment(s)."));
    }

    let comments_only = !state_changed && fresh_comments > 0;
    (news, comments_only)
}

fn issue_wake_prompt(summary: &IssueSummary, news: &[String]) -> String {
    let context = serde_json::json!({
        "tracker": summary.tracker,
        "scope": summary.scope,
        "key": summary.key,
        "display_key": summary.display_key,
        "url": summary.url,
    });
    format!(
        "Issue {} changed while you were watching it:\nIssue: {context}\n{}",
        summary.display_key,
        news.join("\n")
    )
}

#[cfg(test)]
mod tests {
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
}
