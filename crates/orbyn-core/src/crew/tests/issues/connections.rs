//! Issue tracker connections, listing merges, link management, and thread start atomicity.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use async_trait::async_trait;
use orbyn_contracts::{
    IssueCounts, IssueDetail, IssueKey, IssueList, IssueListFailure, StartIssueThread, TrackerKind,
};

use crate::credentials::Credentials;
use crate::crew::tests::support::harness::{Turn, World, world};
use crate::error::{CoreError, Result};
use crate::issues::{IssueQuery, IssueSource, ScopeList};
use crate::store::TrackerConnection;

use super::support::{Fake, Memory, connect};

/// A source that has another page in every scope, to exercise the cap on emitted cursors.
struct EveryScope;

#[async_trait]
impl IssueSource for EveryScope {
    async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        Ok(ScopeList {
            issues: vec![],
            counts: None,
            next: Some("2.cursor".into()),
        })
    }
    async fn get(&self, _scope: &str, _key: &str) -> Result<IssueDetail> {
        Err(CoreError::NotFound("issue".into()))
    }
}

fn many_scopes(scopes: Vec<String>) -> TrackerConnection {
    TrackerConnection {
        tracker: TrackerKind::Gitlab,
        host: Some("https://gitlab.example.test".into()),
        scopes,
    }
}

async fn ready() -> (World, Arc<Fake>, Arc<Fake>) {
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    w.core
        .issues
        .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
    let gitlab = Fake::new(
        TrackerKind::Gitlab,
        &[("1", "2026-11-03T00:00:00Z"), ("2", "2026-11-01T00:00:00Z")],
        false,
    );
    let forgejo = Fake::new(
        TrackerKind::Forgejo,
        &[("9", "2026-11-02T00:00:00Z")],
        false,
    );
    w.core
        .issues
        .set_source(TrackerKind::Gitlab, gitlab.clone());
    w.core
        .issues
        .set_source(TrackerKind::Forgejo, forgejo.clone());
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
    (w, gitlab, forgejo)
}

/// The failure the list reports for `tracker`, found by the tracker it names: a test states which
/// tracker failed, never where its row sits among the others.
pub(super) fn failure(list: &IssueList, tracker: TrackerKind) -> &IssueListFailure {
    list.failed
        .iter()
        .find(|row| row.tracker == tracker)
        .expect("the tracker that failed")
}

#[tokio::test]
async fn a_connection_keeps_its_host_and_never_the_token() {
    let (w, _, _) = ready().await;
    let rows = w.core.issue_trackers().await.unwrap();
    let text = serde_json::to_string(&rows).unwrap();
    assert!(!text.contains("secret"), "{text}");
    let gitlab = rows
        .iter()
        .find(|r| r.tracker == TrackerKind::Gitlab)
        .unwrap();
    assert!(gitlab.connected);
    assert_eq!(
        gitlab.host.as_deref(),
        Some("https://gitlab.com"),
        "GitLab defaults to gitlab.com"
    );
    let forgejo = rows
        .iter()
        .find(|r| r.tracker == TrackerKind::Forgejo)
        .unwrap();
    assert_eq!(forgejo.host.as_deref(), Some("https://code.example.org"));
    let stored = format!("{:?}", w.core.store.tracker_connections().unwrap());
    assert!(!stored.contains("secret"), "{stored}");
}

#[tokio::test]
async fn a_bad_host_or_a_missing_token_is_refused_and_saves_nothing() {
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    w.core
        .issues
        .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
    for (kind, input) in [
        (
            TrackerKind::Gitlab,
            connect(Some("http://gitlab.com"), Some("tok")),
        ),
        (
            TrackerKind::Gitlab,
            connect(Some("https://user:pw@gitlab.com"), Some("tok")),
        ),
        (TrackerKind::Forgejo, connect(None, Some("tok"))),
        (
            TrackerKind::Linear,
            connect(Some("https://evil.example"), Some("tok")),
        ),
        (TrackerKind::Gitlab, connect(None, None)),
        (TrackerKind::Gitlab, connect(None, Some("has space"))),
        (TrackerKind::Github, connect(None, Some("tok"))),
    ] {
        assert!(
            w.core.connect_issue_tracker(kind, input).await.is_err(),
            "{kind:?}"
        );
    }
    assert!(w.core.store.tracker_connections().unwrap().is_empty());
}

#[tokio::test]
async fn a_listing_merges_trackers_newest_first_and_reads_each_scope_once_in_thirty_seconds() {
    let (w, gitlab, _) = ready().await;
    let list = w.core.list_issues(&IssueQuery::default()).await.unwrap();
    let keys: Vec<&str> = list.issues.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, ["1", "9", "2"], "newest update first across trackers");
    assert_eq!(
        list.counts,
        Some(IssueCounts {
            open: 4,
            closed: 10
        })
    );
    w.core.list_issues(&IssueQuery::default()).await.unwrap();
    assert_eq!(
        gitlab.lists.load(Ordering::SeqCst),
        1,
        "the second read came from the cache"
    );
    let only = w
        .core
        .list_issues(&IssueQuery {
            tracker: Some(TrackerKind::Forgejo),
            ..IssueQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(only.issues.len(), 1);
}

#[tokio::test]
async fn next_cursors_are_capped_to_fifty_and_four_kibibytes() {
    let (w, _, _) = ready().await;
    w.core
        .issues
        .set_source(TrackerKind::Gitlab, Arc::new(EveryScope));
    let short: Vec<String> = (0..60).map(|i| format!("grp/p{i:02}")).collect();
    w.core
        .store
        .put_tracker(&many_scopes(short.clone()), "2026-11-01T00:00:00Z")
        .unwrap();
    let list = w
        .core
        .list_issues(&IssueQuery {
            tracker: Some(TrackerKind::Gitlab),
            ..IssueQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(list.next_cursors.len(), 50, "at most fifty cursors");
    let expected: Vec<String> = short
        .iter()
        .take(50)
        .map(|scope| format!("gitlab {scope}"))
        .collect();
    assert_eq!(
        list.next_cursors.keys().cloned().collect::<Vec<_>>(),
        expected,
        "the kept cursors are the first in key order"
    );

    let long: Vec<String> = (0..60)
        .map(|i| format!("grp/{i:02}{}", "x".repeat(150)))
        .collect();
    w.core
        .store
        .put_tracker(&many_scopes(long.clone()), "2026-11-01T00:00:00Z")
        .unwrap();
    let list = w
        .core
        .list_issues(&IssueQuery {
            tracker: Some(TrackerKind::Gitlab),
            ..IssueQuery::default()
        })
        .await
        .unwrap();
    let json = serde_json::to_string(&list.next_cursors).unwrap();
    let kept = list.next_cursors.len();
    assert!(json.len() <= 4096, "{} bytes of cursors", json.len());
    assert!(kept < 50, "the bytes cap bites before the count cap");
    let expected: Vec<String> = long
        .iter()
        .take(kept)
        .map(|scope| format!("gitlab {scope}"))
        .collect();
    assert_eq!(
        list.next_cursors.keys().cloned().collect::<Vec<_>>(),
        expected,
        "the kept cursors are the first in key order"
    );
}

#[tokio::test]
async fn a_tracker_that_fails_is_reported_while_another_answers() {
    let (w, _, _) = ready().await;
    w.core.issues.set_source(
        TrackerKind::Forgejo,
        Fake::new(TrackerKind::Forgejo, &[], true),
    );
    let list = w
        .core
        .list_issues(&IssueQuery {
            text: "x".into(),
            ..IssueQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(list.issues.len(), 2, "GitLab still answered");
    assert_eq!(list.failed.len(), 1);
    assert_eq!(
        failure(&list, TrackerKind::Forgejo).message,
        "The tracker did not answer."
    );
    assert_eq!(
        list.counts, None,
        "totals are not claimed when one tracker could not say"
    );
}

#[tokio::test]
async fn a_link_is_added_read_back_and_removed_from_that_thread_only() {
    let (w, _, _) = ready().await;
    let key = IssueKey {
        tracker: TrackerKind::Gitlab,
        scope: "team/app".into(),
        key: "1".into(),
    };
    w.core.link_issue(&w.lead, &key).await.unwrap();
    w.core.link_issue(&w.lead, &key).await.unwrap();
    let links = w.core.issue_links().unwrap();
    let lead_links = links.get(&w.lead).expect("the lead's links");
    assert_eq!(lead_links.len(), 1, "linking twice is one link");
    let link = lead_links
        .iter()
        .find(|link| link.key == "1")
        .expect("the link to issue 1");
    assert_eq!(link.display_key, "#1");
    assert_eq!(
        w.core.issue(&key).await.unwrap().linked_threads,
        std::slice::from_ref(&w.lead)
    );
    w.core.unlink_issue(&w.lead, &key).unwrap();
    assert!(w.core.issue_links().unwrap().is_empty());
    assert!(w.core.link_issue("no-such-thread", &key).await.is_err());
    let missing = IssueKey {
        key: "404".into(),
        ..key.clone()
    };
    assert!(
        matches!(
            w.core.link_issue(&w.lead, &missing).await,
            Err(CoreError::NotFound(_))
        ),
        "a number the tracker lacks"
    );
}

#[tokio::test]
async fn a_scope_outside_the_connection_is_refused_and_so_is_a_tracker_not_connected() {
    let (w, _, _) = ready().await;
    let outside = IssueKey {
        tracker: TrackerKind::Gitlab,
        scope: "someone/else".into(),
        key: "1".into(),
    };
    assert!(matches!(
        w.core.issue(&outside).await,
        Err(CoreError::Invalid(_))
    ));
    let linear = IssueKey {
        tracker: TrackerKind::Linear,
        scope: "ENG".into(),
        key: "ENG-1".into(),
    };
    assert!(matches!(
        w.core.issue(&linear).await,
        Err(CoreError::TrackerNotConnected(_))
    ));
}

#[tokio::test]
async fn the_draft_frames_the_issue_text_as_data() {
    let (w, _, _) = ready().await;
    let key = IssueKey {
        tracker: TrackerKind::Gitlab,
        scope: "team/app".into(),
        key: "1".into(),
    };
    let draft = w.core.issue_draft(&key).await.unwrap().message;
    assert!(
        draft.starts_with("Work on #1 \"Issue 1\" (gitlab team/app,"),
        "{draft}"
    );
    assert!(
        draft.contains("<<<ISSUE TEXT\nIt breaks.\nISSUE TEXT>>>"),
        "{draft}"
    );
}

#[tokio::test]
async fn a_thread_start_that_cannot_finish_creates_no_thread() {
    let (w, _, _) = ready().await;
    let before = w
        .core
        .store
        .list_threads(None, false)
        .map(|t| t.len())
        .unwrap_or(0);
    let start = |message: &str, project: &str, key: &str| StartIssueThread {
        tracker: TrackerKind::Gitlab,
        scope: "team/app".into(),
        key: key.into(),
        message: message.into(),
        project_id: project.into(),
    };
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    assert!(
        w.core
            .start_issue_thread(start("  ", &project, "1"))
            .await
            .is_err(),
        "an empty message"
    );
    assert!(
        w.core
            .start_issue_thread(start("go", "no-project", "1"))
            .await
            .is_err(),
        "an unknown project"
    );
    assert!(
        w.core
            .start_issue_thread(start("go", &project, "404"))
            .await
            .is_err(),
        "an issue the tracker lacks"
    );
    assert!(
        w.core
            .start_issue_thread(start("go", &project, "1"))
            .await
            .is_err(),
        "no default engine is set"
    );
    assert_eq!(
        w.core
            .store
            .list_threads(None, false)
            .map(|t| t.len())
            .unwrap_or(0),
        before
    );
}
