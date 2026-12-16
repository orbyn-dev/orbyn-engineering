//! `find_issues_detailed`: a tracker that could not be read is named while the others' issues still come back, and "no such
//! issue" is an answer, not a failure. The plain `find_issues` is the same list without the failures.

use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{IssueDetail, IssueFind, TrackerKind};

use crate::credentials::Credentials;
use crate::crew::tests::issues::support::{Memory, connect, issue};
use crate::crew::tests::support::harness::{Turn, World, world};
use crate::error::{CoreError, Result};
use crate::issues::{IssueQuery, IssueSource, ScopeList};

/// A tracker with one issue, `1`, that is either readable or answers "did not answer" to every call.
struct Source {
    tracker: TrackerKind,
    down: bool,
}

#[async_trait]
impl IssueSource for Source {
    async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        if self.down {
            return Err(CoreError::TrackerUnavailable("down".into()));
        }
        Ok(ScopeList {
            issues: vec![issue(self.tracker, "1", "2026-11-03T00:00:00Z")],
            counts: None,
            next: None,
        })
    }
    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        if self.down {
            return Err(CoreError::TrackerUnavailable("down".into()));
        }
        if key != "1" {
            return Err(CoreError::NotFound("issue".into()));
        }
        let mut summary = issue(self.tracker, "1", "2026-11-03T00:00:00Z");
        summary.scope = scope.to_owned();
        Ok(IssueDetail {
            summary,
            body: String::new(),
            comments: vec![],
            linked_pull_requests: vec![],
            linked_threads: vec![],
            activity: vec![],
            reactions: None,
            states: None,
        })
    }
}

/// GitLab and Forgejo connected; Forgejo is down when `forgejo_down`.
async fn ready(forgejo_down: bool) -> World {
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    w.core
        .issues
        .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
    for (tracker, down) in [
        (TrackerKind::Gitlab, false),
        (TrackerKind::Forgejo, forgejo_down),
    ] {
        w.core
            .issues
            .set_source(tracker, Arc::new(Source { tracker, down }));
    }
    w.core
        .connect_issue_tracker(TrackerKind::Gitlab, connect(None, Some("glpat-secret123")))
        .await
        .unwrap();
    w.core
        .connect_issue_tracker(
            TrackerKind::Forgejo,
            connect(Some("https://code.example.org"), Some("fj-secret456")),
        )
        .await
        .unwrap();
    w
}

fn trackers(found: &IssueFind) -> Vec<TrackerKind> {
    found.issues.iter().map(|i| i.tracker).collect()
}

#[tokio::test]
async fn a_number_names_the_tracker_that_failed_and_keeps_the_others_issues() {
    let w = ready(true).await;
    let found = w.core.find_issues_detailed("1").await.unwrap();
    assert_eq!(trackers(&found), [TrackerKind::Gitlab]);
    assert_eq!(found.failed.len(), 1, "{:?}", found.failed);
    assert_eq!(found.failed[0].tracker, TrackerKind::Forgejo);
    assert!(!found.failed[0].message.is_empty());
    let plain = w.core.find_issues("1").await.unwrap();
    assert_eq!(plain, found.issues, "the plain read is the same list");
}

#[tokio::test]
async fn words_name_the_tracker_that_failed_and_keep_the_others_issues() {
    let w = ready(true).await;
    let found = w.core.find_issues_detailed("broken").await.unwrap();
    assert_eq!(trackers(&found), [TrackerKind::Gitlab]);
    assert_eq!(found.failed.len(), 1);
    assert_eq!(found.failed[0].tracker, TrackerKind::Forgejo);
}

#[tokio::test]
async fn no_such_issue_is_an_answer_and_names_no_tracker() {
    let w = ready(false).await;
    let missing = w.core.find_issues_detailed("999").await.unwrap();
    assert!(missing.issues.is_empty());
    assert!(missing.failed.is_empty(), "{:?}", missing.failed);
    let both = w.core.find_issues_detailed("1").await.unwrap();
    assert_eq!(both.issues.len(), 2);
    assert!(both.failed.is_empty());
}
