//! Issues through a real core: connections keep no token, a listing merges trackers, links and the thread
//! start leave nothing behind when they fail (docs/issues.md).

use super::harness::{Turn, world};
use crate::credentials::{Credentials, Failure, SecretBackend};
use crate::error::{CoreError, Result};
use crate::issues::{IssueQuery, IssueSource, ScopeList};
use crate::store::TrackerConnection;
use async_trait::async_trait;
use orbyn_contracts::{
    ConnectTracker, IssueCounts, IssueDetail, IssueKey, IssueList, IssueListFailure, IssueState,
    IssueStateCategory, IssueSummary, IssueTemplate, StartIssueThread, TrackerKind,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

#[derive(Default)]
pub(super) struct Memory(Mutex<HashMap<(String, String), Vec<u8>>>);

impl SecretBackend for Memory {
    fn get(&self, s: &str, a: &str) -> std::result::Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(&(s.into(), a.into()))
            .cloned()
            .map(Zeroizing::new))
    }
    fn set(&self, s: &str, a: &str, b: &[u8]) -> std::result::Result<(), Failure> {
        self.0
            .lock()
            .unwrap()
            .insert((s.into(), a.into()), b.to_vec());
        Ok(())
    }
    fn delete(&self, s: &str, a: &str) -> std::result::Result<(), Failure> {
        self.0.lock().unwrap().remove(&(s.into(), a.into()));
        Ok(())
    }
}

pub(super) fn issue(tracker: TrackerKind, key: &str, updated: &str) -> IssueSummary {
    IssueSummary {
        tracker,
        scope: "team/app".into(),
        key: key.into(),
        display_key: format!("#{key}"),
        title: format!("Issue {key}"),
        url: format!("https://example.test/{key}"),
        author: None,
        state: IssueState {
            category: IssueStateCategory::Open,
            name: "Open".into(),
            close_reason: None,
        },
        created_at: "2026-11-01T00:00:00Z".into(),
        updated_at: updated.into(),
        closed_at: None,
        assignees: vec![],
        labels: vec![],
        comment_count: 0,
    }
}

struct Fake {
    tracker: TrackerKind,
    keys: Vec<(&'static str, &'static str)>,
    fail: bool,
    lists: AtomicUsize,
}

impl Fake {
    fn new(tracker: TrackerKind, keys: &[(&'static str, &'static str)], fail: bool) -> Arc<Self> {
        Arc::new(Self {
            tracker,
            keys: keys.to_vec(),
            fail,
            lists: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl IssueSource for Fake {
    async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(CoreError::TrackerUnavailable(
                "The tracker did not answer.".into(),
            ));
        }
        Ok(ScopeList {
            issues: self
                .keys
                .iter()
                .map(|(k, u)| issue(self.tracker, k, u))
                .collect(),
            counts: Some(IssueCounts { open: 2, closed: 5 }),
            next: None,
        })
    }
    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        let (k, u) = self
            .keys
            .iter()
            .find(|(k, _)| *k == key)
            .ok_or_else(|| CoreError::NotFound("issue".into()))?;
        let mut summary = issue(self.tracker, k, u);
        summary.scope = scope.to_owned();
        Ok(IssueDetail {
            summary,
            body: "It breaks.".into(),
            comments: vec![],
            linked_pull_requests: vec![],
            linked_threads: vec![],
            activity: vec![],
            reactions: None,
            states: None,
        })
    }
}

pub(super) fn connect(host: Option<&str>, token: Option<&str>) -> ConnectTracker {
    ConnectTracker {
        host: host.map(str::to_owned),
        scope: Some("team/app".into()),
        token: token.map(str::to_owned),
    }
}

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

async fn ready() -> (super::harness::World, Arc<Fake>, Arc<Fake>) {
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
fn failure(list: &IssueList, tracker: TrackerKind) -> &IssueListFailure {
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

mod provider_contract {
    use super::*;
    use crate::app::Core;
    use crate::issues::fake_http::{Reply, Seen, Server};
    use crate::issues::{Azure, Forgejo, GitLab};
    use base64::Engine as _;
    use serde_json::{Value, json};
    use std::time::Duration;

    const LINEAR_TOKEN: &str = "lin-secret789";

    #[derive(Clone, Copy, Debug)]
    enum Provider {
        Gitlab,
        Forgejo,
        Azure,
        Linear,
    }

    const ALL_PROVIDERS: [Provider; 4] = [
        Provider::Gitlab,
        Provider::Forgejo,
        Provider::Azure,
        Provider::Linear,
    ];

    fn gitlab_row(req: &Seen, iid: u64) -> Value {
        json!({ "iid": iid, "title": format!("Issue {iid}"), "state": "opened",
            "web_url": format!("http://{}/team/app/-/issues/{iid}", req.header("host").unwrap_or_default()),
            "created_at": "2026-11-01T00:00:00Z", "updated_at": format!("2026-11-0{iid}T00:00:00Z"),
            "labels": [], "assignees": [], "user_notes_count": 0, "description": "Body" })
    }

    fn forgejo_row(req: &Seen, number: u64) -> Value {
        json!({ "number": number, "title": format!("Issue {number}"), "state": "open",
            "html_url": format!("http://{}/team/app/issues/{number}", req.header("host").unwrap_or_default()),
            "created_at": "2026-11-01T00:00:00Z", "updated_at": format!("2026-11-0{number}T00:00:00Z"),
            "user": { "login": "ann" }, "labels": [], "assignees": [], "comments": 0, "body": "Body" })
    }

    fn azure_row(id: u64) -> Value {
        json!({ "id": id, "fields": {
            "System.Title": format!("Work item {id}"),
            "System.State": "New",
            "System.Description": "Body",
            "System.CreatedBy": { "uniqueName": "ann@example.test" },
            "System.CreatedDate": "2026-11-01T00:00:00Z",
            "System.ChangedDate": "2026-11-02T00:00:00Z"
        } })
    }

    fn basic(token: &str) -> String {
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!(":{token}"))
        )
    }

    fn linear_row(identifier: &str, updated: &str) -> Value {
        json!({
            "identifier": identifier,
            "title": format!("Issue {identifier}"),
            "description": "Body",
            "url": format!("https://linear.app/orbyn/issue/{identifier}"),
            "createdAt": "2026-11-01T00:00:00Z",
            "updatedAt": updated,
            "completedAt": null,
            "canceledAt": null,
            "state": { "name": "In Progress", "type": "started" },
            "creator": { "name": "ann", "displayName": "Ann" },
            "assignee": { "name": "bo", "displayName": "Bo" },
            "labels": { "nodes": [{ "name": "bug" }] }
        })
    }

    fn linear_query(req: &Seen) -> String {
        req.json()
            .and_then(|body| body.get("query").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default()
    }

    fn linear_team(req: &Seen) -> String {
        req.json()
            .and_then(|body| {
                body.get("variables")?
                    .get("team")?
                    .as_str()
                    .map(str::to_owned)
            })
            .unwrap_or_default()
    }

    fn linear_answer(req: &Seen) -> Reply {
        let query = linear_query(req);
        if query.contains("OrbynTeams") {
            return Reply::json(&json!({
                "data": { "teams": { "nodes": [{ "key": "ENG" }, { "key": "OPS" }] } }
            }));
        }
        let team = linear_team(req);
        let (identifier, updated) = if team == "OPS" {
            ("OPS-2", "2026-11-03T00:00:00Z")
        } else {
            ("ENG-1", "2026-11-02T00:00:00Z")
        };
        if query.contains("OrbynIssue(") {
            let mut issue = linear_row(identifier, updated);
            issue["description"] = json!("It breaks.");
            issue["comments"] = json!({ "nodes": [] });
            return Reply::json(&json!({ "data": { "issue": issue } }));
        }
        Reply::json(&json!({
            "data": {
                "issues": {
                    "nodes": [linear_row(identifier, updated)],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                }
            }
        }))
    }

    fn connect_linear(scope: Option<&str>) -> ConnectTracker {
        ConnectTracker {
            host: None,
            scope: scope.map(str::to_owned),
            token: Some(LINEAR_TOKEN.to_owned()),
        }
    }

    async fn connected_linear(
        server: &Server,
        scope: Option<&str>,
    ) -> super::super::harness::World {
        let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
        w.core
            .issues
            .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
        w.core
            .connect_issue_tracker(TrackerKind::Linear, connect_linear(scope))
            .await
            .unwrap();
        w.core.issues.set_linear_test_base(&server.base);
        w
    }

    impl Provider {
        fn kind(self) -> TrackerKind {
            match self {
                Self::Gitlab => TrackerKind::Gitlab,
                Self::Forgejo => TrackerKind::Forgejo,
                Self::Azure => TrackerKind::AzureDevops,
                Self::Linear => TrackerKind::Linear,
            }
        }

        fn display_name(self) -> &'static str {
            match self {
                Self::Gitlab => "GitLab",
                Self::Forgejo => "Forgejo",
                Self::Azure => "Azure DevOps",
                Self::Linear => "Linear",
            }
        }

        fn token(self) -> &'static str {
            match self {
                Self::Gitlab => "glpat-secret123",
                Self::Forgejo => "fj-secret456",
                Self::Azure => "azure-secret789",
                Self::Linear => LINEAR_TOKEN,
            }
        }

        fn plain_http_host(self) -> &'static str {
            match self {
                Self::Gitlab => "http://gitlab.example.test",
                Self::Forgejo => "http://forgejo.example.test",
                Self::Azure => "http://dev.azure.com/org",
                Self::Linear => "http://api.linear.app",
            }
        }

        fn scope(self) -> &'static str {
            match self {
                Self::Gitlab | Self::Forgejo => "team/app",
                Self::Azure => "org/proj",
                Self::Linear => "ENG",
            }
        }

        fn outside_scopes(self) -> &'static [&'static str] {
            match self {
                Self::Gitlab | Self::Forgejo => &["other/proj", "team/other"],
                Self::Azure => &["other/proj", "org/other"],
                Self::Linear => &["OPS", "eng", "ENG-1"],
            }
        }

        fn key(self, scope: &str) -> IssueKey {
            IssueKey {
                tracker: self.kind(),
                scope: scope.into(),
                key: match self {
                    Self::Linear => "ENG-1".into(),
                    _ => "1".into(),
                },
            }
        }

        fn expected_display_key(self) -> &'static str {
            match self {
                Self::Linear => "ENG-1",
                _ => "#1",
            }
        }

        fn forged_cursor(self) -> (&'static str, &'static str) {
            match self {
                Self::Gitlab => ("gitlab team/app", "2.0000000000000000"),
                Self::Forgejo => ("forgejo team/app", "2.0000000000000000"),
                Self::Azure => ("azure_devops org/proj", "50.0000000000000000"),
                Self::Linear => ("linear ENG", "0000000000000000.end-1"),
            }
        }

        fn unnamed_cursor(self) -> (&'static str, &'static str) {
            match self {
                Self::Gitlab => ("gitlab team/elsewhere", "2.x"),
                Self::Forgejo => ("forgejo team/elsewhere", "2.x"),
                Self::Azure => ("azure_devops org/elsewhere", "50.x"),
                Self::Linear => ("linear OTHER", "0000000000000000.x"),
            }
        }

        fn connect_input(self) -> ConnectTracker {
            match self {
                Self::Gitlab => connect(Some("https://gitlab.example.test"), Some(self.token())),
                Self::Forgejo => connect(Some("https://forgejo.example.test"), Some(self.token())),
                Self::Azure => ConnectTracker {
                    host: Some("https://dev.azure.com/org".into()),
                    scope: Some("org/proj".into()),
                    token: Some(self.token().into()),
                },
                Self::Linear => connect_linear(Some("ENG")),
            }
        }

        fn set_test_source(self, core: &Core, base: &str) {
            match self {
                Self::Gitlab => core.issues.set_source(
                    TrackerKind::Gitlab,
                    Arc::new(GitLab::for_test(base, self.token(), Duration::from_secs(5))),
                ),
                Self::Forgejo => core.issues.set_source(
                    TrackerKind::Forgejo,
                    Arc::new(Forgejo::for_test(
                        base,
                        self.token(),
                        Duration::from_secs(5),
                    )),
                ),
                Self::Azure => core.issues.set_source(
                    TrackerKind::AzureDevops,
                    Arc::new(Azure::for_test(base, self.token(), Duration::from_secs(5))),
                ),
                Self::Linear => core.issues.set_linear_test_base(base),
            }
        }

        fn set_test_base(self, core: &Core, base: &str) {
            match self {
                Self::Gitlab => core.issues.set_gitlab_test_base(base),
                Self::Forgejo => core.issues.set_forgejo_test_base(base),
                Self::Azure => core.issues.set_azure_test_base(base),
                Self::Linear => core.issues.set_linear_test_base(base),
            }
        }

        fn source(self, core: &Core) -> Result<Arc<dyn IssueSource>> {
            match self {
                Self::Gitlab => core.gitlab_source(),
                Self::Forgejo => core.forgejo_source(),
                Self::Azure => core.azure_source(),
                Self::Linear => core.linear_source(),
            }
        }

        async fn connected(self, server: &Server) -> super::super::harness::World {
            let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
            w.core
                .issues
                .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
            if !matches!(self, Self::Linear) {
                self.set_test_source(&w.core, &server.base);
            }
            w.core
                .connect_issue_tracker(self.kind(), self.connect_input())
                .await
                .unwrap();
            if matches!(self, Self::Linear) {
                w.core.issues.set_linear_test_base(&server.base);
            }
            w
        }

        async fn server(self) -> Server {
            match self {
                Self::Gitlab => {
                    Server::start(|req| {
                        if req.path().ends_with("/notes") {
                            Reply::json(&json!([]))
                        } else if req.path().ends_with("/issues") {
                            Reply::json(&json!([gitlab_row(req, 1)]))
                        } else {
                            Reply::json(&gitlab_row(req, 1))
                        }
                    })
                    .await
                }
                Self::Forgejo => {
                    Server::start(|req| {
                        if req.path().ends_with("/comments") {
                            Reply::json(&json!([]))
                        } else if req.path().ends_with("/issues") {
                            Reply::json(&json!([forgejo_row(req, 1)]))
                        } else {
                            Reply::json(&forgejo_row(req, 1))
                        }
                    })
                    .await
                }
                Self::Azure => {
                    Server::start(|req| {
                        if req.path().ends_with("/comments") {
                            Reply::json(&json!({ "count": 0, "comments": [] }))
                        } else if req.path().ends_with("/wiql") {
                            Reply::json(&json!({ "workItems": [{ "id": 1 }] }))
                        } else if req.path().ends_with("/workitems") {
                            Reply::json(&json!({ "count": 1, "value": [azure_row(1)] }))
                        } else {
                            Reply::json(&azure_row(1))
                        }
                    })
                    .await
                }
                Self::Linear => Server::start(linear_answer).await,
            }
        }

        fn saw_detail_request(self, seen: &[Seen]) -> bool {
            match self {
                Self::Gitlab => seen
                    .iter()
                    .any(|r| r.path() == "/api/v4/projects/team%2Fapp/issues/1"),
                Self::Forgejo => seen
                    .iter()
                    .any(|r| r.path() == "/api/v1/repos/team/app/issues/1"),
                Self::Azure => seen
                    .iter()
                    .any(|r| r.path() == "/org/proj/_apis/wit/workitems/1"),
                Self::Linear => seen.iter().any(|r| linear_query(r).contains("OrbynIssue(")),
            }
        }

        fn assert_auth_headers(self, seen: &[Seen]) {
            match self {
                Self::Gitlab => assert!(
                    seen.iter()
                        .all(|r| r.header("private-token") == Some(self.token())),
                    "{self:?}: {seen:?}"
                ),
                Self::Forgejo => {
                    let expected = format!("token {}", self.token());
                    assert!(
                        seen.iter()
                            .all(|r| r.header("authorization") == Some(expected.as_str())),
                        "{self:?}: {seen:?}"
                    );
                }
                Self::Azure => {
                    let expected = basic(self.token());
                    assert!(
                        seen.iter()
                            .all(|r| r.header("authorization") == Some(expected.as_str())),
                        "{self:?}: {seen:?}"
                    );
                }
                Self::Linear => {
                    assert!(
                        seen.iter()
                            .all(|r| r.header("authorization") == Some(self.token())),
                        "{self:?}: {seen:?}"
                    );
                    assert!(
                        seen.iter().all(|r| !r
                            .header("authorization")
                            .unwrap_or_default()
                            .starts_with("Bearer ")),
                        "Linear personal keys take no Bearer prefix"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn a_scope_outside_the_connection_is_refused_with_no_request_sent_for_all_providers() {
        for provider in ALL_PROVIDERS {
            let server = provider.server().await;
            let w = provider.connected(&server).await;
            for scope in provider.outside_scopes() {
                let outside = w.core.issue(&provider.key(scope)).await;
                assert!(
                    matches!(outside, Err(CoreError::Invalid(_))),
                    "{provider:?} {scope}: {outside:?}"
                );
                let draft = w.core.issue_draft(&provider.key(scope)).await;
                assert!(
                    matches!(draft, Err(CoreError::Invalid(_))),
                    "{provider:?} draft {scope}: {draft:?}"
                );
            }
            assert!(
                server.seen().is_empty(),
                "{provider:?}: nothing was sent for outside scopes"
            );
            let detail = w.core.issue(&provider.key(provider.scope())).await.unwrap();
            assert_eq!(detail.summary.display_key, provider.expected_display_key());
            if matches!(provider, Provider::Linear) {
                assert_eq!(detail.body, "It breaks.");
            }
            assert!(
                provider.saw_detail_request(&server.seen()),
                "{provider:?}: expected detail request"
            );
        }
    }

    #[tokio::test]
    async fn a_failing_provider_is_reported_with_fixed_copy_and_a_wait_when_rate_limited() {
        for provider in ALL_PROVIDERS {
            let server = Server::start(|_| Reply::status(500)).await;
            let w = provider.connected(&server).await;
            let list = w.core.list_issues(&IssueQuery::default()).await.unwrap();
            assert!(list.issues.is_empty(), "{provider:?}");
            assert_eq!(list.failed.len(), 1, "{provider:?}");
            assert_eq!(
                failure(&list, provider.kind()).message,
                format!("{} did not answer.", provider.display_name()),
                "{provider:?}"
            );
            let text = format!("{list:?}");
            assert!(!text.contains("secret"), "{provider:?}: {text}");

            let limited = Server::start(|_| Reply::status(429).header("retry-after", "42")).await;
            provider.set_test_source(&w.core, &limited.base);
            let list = w.core.list_issues(&IssueQuery::default()).await.unwrap();
            let failed = failure(&list, provider.kind());
            assert!(
                failed.message.contains("42 seconds"),
                "{provider:?}: {list:?}"
            );
            let text = format!("{list:?}");
            assert!(!text.contains("secret"), "{provider:?}: {text}");
            let one = w.core.issue(&provider.key(provider.scope())).await;
            assert!(
                matches!(one, Err(CoreError::TrackerRateLimited(_))),
                "{provider:?}: {one:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_forged_cursor_is_a_listing_error_not_a_failed_tracker_for_all_providers() {
        for provider in ALL_PROVIDERS {
            let server = provider.server().await;
            let w = provider.connected(&server).await;
            let before = server.seen().len();
            let (forged_key, forged_val) = provider.forged_cursor();
            let forged = w
                .core
                .list_issues(&IssueQuery {
                    tracker: Some(provider.kind()),
                    cursors: [(forged_key.to_owned(), forged_val.to_owned())].into(),
                    ..IssueQuery::default()
                })
                .await;
            assert!(
                matches!(&forged, Err(CoreError::Invalid(_))),
                "{provider:?}: a cursor we did not issue is a 400, not a failed tracker: {forged:?}"
            );
            assert_eq!(
                server.seen().len(),
                before,
                "{provider:?}: nothing was sent"
            );

            let (unnamed_key, unnamed_val) = provider.unnamed_cursor();
            let unnamed = w
                .core
                .list_issues(&IssueQuery {
                    tracker: Some(provider.kind()),
                    cursors: [(unnamed_key.to_owned(), unnamed_val.to_owned())].into(),
                    ..IssueQuery::default()
                })
                .await
                .unwrap();
            assert!(
                unnamed.issues.is_empty() && unnamed.failed.is_empty(),
                "{provider:?}"
            );
            assert_eq!(
                server.seen().len(),
                before,
                "{provider:?}: an unnamed scope is not read"
            );
        }
    }

    #[tokio::test]
    async fn provider_source_needs_a_connection_and_refuses_a_stored_plain_http_host() {
        for provider in ALL_PROVIDERS {
            let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
            w.core
                .issues
                .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
            let missing = provider.source(&w.core).err().expect("no connection");
            assert!(
                matches!(missing, CoreError::TrackerNotConnected(_)),
                "{provider:?}: {missing:?}"
            );
            w.core
                .connect_issue_tracker(provider.kind(), provider.connect_input())
                .await
                .unwrap();
            w.core
                .store
                .put_tracker(
                    &TrackerConnection {
                        tracker: provider.kind(),
                        host: Some(provider.plain_http_host().into()),
                        scopes: vec![provider.scope().into()],
                    },
                    "2026-11-01T00:00:00Z",
                )
                .unwrap();
            let plain = provider.source(&w.core).err().expect("a plain http host");
            assert!(
                matches!(plain, CoreError::Invalid(_)),
                "{provider:?}: {plain:?}"
            );
        }
    }

    #[tokio::test]
    async fn provider_source_sends_the_keychain_token_to_the_stored_connection_host() {
        for provider in ALL_PROVIDERS {
            let server = provider.server().await;
            let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
            w.core
                .issues
                .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
            w.core
                .connect_issue_tracker(provider.kind(), provider.connect_input())
                .await
                .unwrap();
            provider.set_test_base(&w.core, &server.base);
            let source = provider.source(&w.core).expect("a provider source");
            source
                .list(provider.scope(), &IssueQuery::default())
                .await
                .unwrap();
            let seen = server.seen();
            assert!(!seen.is_empty(), "{provider:?}: the source sent a request");
            provider.assert_auth_headers(&seen);
        }
    }

    #[tokio::test]
    async fn gitlab_carrying_on_reads_only_the_scopes_named_in_the_cursors() {
        let server = Server::start(|req| {
            if req.path().ends_with("/issues_statistics") {
                return Reply::status(500);
            }
            if req.param("page").as_deref() == Some("1") {
                Reply::json(&json!([gitlab_row(req, 1)])).header("x-next-page", "2")
            } else {
                Reply::json(&json!([gitlab_row(req, 2)])).header("x-next-page", "")
            }
        })
        .await;
        let w = Provider::Gitlab.connected(&server).await;
        let first = w.core.list_issues(&IssueQuery::default()).await.unwrap();
        assert_eq!(first.issues.len(), 1, "the first page holds one issue");
        let page = first.issues.first().expect("the first page's issue");
        assert_eq!(page.key, "1");
        assert!(first.next_cursors.contains_key("gitlab team/app"));
        let second = w
            .core
            .list_issues(&IssueQuery {
                cursors: first.next_cursors.clone(),
                ..IssueQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(second.issues.len(), 1);
        let page = second.issues.first().expect("the carried-on page's issue");
        assert_eq!(page.key, "2");
        assert!(second.next_cursors.is_empty());
    }

    #[tokio::test]
    async fn a_comma_in_a_gitlab_label_is_a_listing_error_and_not_a_failed_tracker() {
        let server = Server::start(|_| Reply::json(&json!([]))).await;
        let w = Provider::Gitlab.connected(&server).await;
        let before = server.seen().len();
        let list = w
            .core
            .list_issues(&IssueQuery {
                tracker: Some(TrackerKind::Gitlab),
                labels: vec!["a,b".into()],
                ..IssueQuery::default()
            })
            .await;
        assert!(
            matches!(&list, Err(CoreError::Invalid(_))),
            "GitLab's comma-label refusal is a 400: {list:?}"
        );
        assert_eq!(server.seen().len(), before, "refused before any request");
    }

    #[tokio::test]
    async fn a_bad_azure_host_or_scope_is_refused_at_connect_and_saves_nothing() {
        let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
        w.core
            .issues
            .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
        for (host, scope) in [
            ("https://dev.azure.com.evil.com", "org/proj"),
            ("https://dev.azure.com/org/proj", "org/proj"),
            ("https://dev.azure.com/org", "org/.."),
            ("https://dev.azure.com/org", "org/proj/extra"),
        ] {
            let error = w
                .core
                .connect_issue_tracker(
                    TrackerKind::AzureDevops,
                    ConnectTracker {
                        host: Some(host.into()),
                        scope: Some(scope.into()),
                        token: Some("azure-secret789".into()),
                    },
                )
                .await;
            assert!(
                matches!(error, Err(CoreError::Invalid(_))),
                "{host} {scope}: {error:?}"
            );
        }
        assert!(w.core.store.tracker_connections().unwrap().is_empty());
        w.core
            .connect_issue_tracker(TrackerKind::AzureDevops, Provider::Azure.connect_input())
            .await
            .unwrap();
        assert_eq!(w.core.store.tracker_connections().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn linear_connect_refuses_a_scope_that_is_not_a_team_key_before_saving_anything() {
        let memory = Arc::new(Memory::default());
        let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
        w.core
            .issues
            .set_credentials(Credentials::new(memory.clone(), "test"));
        for scope in ["eng", "ENG-1", "ENG 1", "ABCDEFGHIJK", "ÉNG"] {
            let refused = w
                .core
                .connect_issue_tracker(TrackerKind::Linear, connect_linear(Some(scope)))
                .await;
            assert!(
                matches!(refused, Err(CoreError::Invalid(_))),
                "{scope}: {refused:?}"
            );
        }
        assert!(w.core.store.tracker_connections().unwrap().is_empty());
        assert!(memory.0.lock().unwrap().is_empty(), "no token was saved");
        let saved = w
            .core
            .connect_issue_tracker(TrackerKind::Linear, connect_linear(Some("ENG")))
            .await
            .unwrap();
        assert_eq!(saved.scope.as_deref(), Some("ENG"));
    }

    #[tokio::test]
    async fn linear_connection_with_no_scope_reads_teams_once_in_the_cache_window() {
        let server = Server::start(linear_answer).await;
        let w = connected_linear(&server, None).await;
        let teams = || {
            server
                .seen()
                .iter()
                .filter(|request| linear_query(request).contains("OrbynTeams"))
                .count()
        };
        w.core.issue(&Provider::Linear.key("ENG")).await.unwrap();
        assert_eq!(teams(), 1);
        w.core.issue(&Provider::Linear.key("ENG")).await.unwrap();
        assert_eq!(teams(), 1, "one detail makes at most one teams read in 30s");
        let found = w.core.find_issues("1").await.unwrap();
        assert!(found.is_empty());
        assert_eq!(teams(), 1, "a bare-number find shares the cached teams");
        w.core
            .connect_issue_tracker(TrackerKind::Linear, connect_linear(None))
            .await
            .unwrap();
        w.core.issue(&Provider::Linear.key("ENG")).await.unwrap();
        assert_eq!(teams(), 2, "connect clears the cached teams");
    }

    #[tokio::test]
    async fn linear_connection_with_no_scope_lists_each_team_its_key_can_see() {
        let server = Server::start(linear_answer).await;
        let w = connected_linear(&server, None).await;
        let list = w.core.list_issues(&IssueQuery::default()).await.unwrap();
        let keys: Vec<&str> = list.issues.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, ["OPS-2", "ENG-1"], "newest update first across teams");
        assert_eq!(list.counts, None, "Linear's totals are Planned");
        assert!(list.failed.is_empty());
        assert!(
            server
                .seen()
                .iter()
                .any(|r| linear_query(r).contains("OrbynTeams")),
            "the teams fallback ran"
        );
        let mut teams: Vec<String> = server
            .seen()
            .iter()
            .filter(|r| linear_query(r).contains("OrbynIssues("))
            .map(linear_team)
            .collect();
        teams.sort();
        assert_eq!(teams, ["ENG", "OPS"]);

        let server = Server::start(linear_answer).await;
        let w = connected_linear(&server, Some("ENG")).await;
        w.core.list_issues(&IssueQuery::default()).await.unwrap();
        assert!(
            !server
                .seen()
                .iter()
                .any(|r| linear_query(r).contains("OrbynTeams")),
            "a stored team key needs no teams read"
        );
    }
}

mod writes {
    //! The issue write routes' owning rules through a real core: which tracker's own write is built, what a write
    //! validates before anything is sent, and what it refuses (docs/issues.md, "Create, comment, react"). The
    //! trackers' wire calls are tested against each tracker's own fake; here the source counts the writes it receives,
    //! so a refusal can be shown to have sent nothing.

    use super::*;
    use crate::issues::{IssueEdit, NewIssue, display_name};
    use orbyn_contracts::{
        CommentIssue, CreateIssue, IssueAssigneeCandidate, IssueCandidateLabel, IssueCandidates,
        IssueCloseReason, IssueComment, IssueReaction, IssueSetStateInput, IssueState,
        IssueStateCategory, IssueUpdateInput, ReactIssue,
    };

    /// A source whose write may or may not be built. Every write it receives is counted; a read answers nothing.
    struct Writes {
        can_write: bool,
        creates: AtomicUsize,
        comments: AtomicUsize,
        reactions: AtomicUsize,
        edits: AtomicUsize,
        /// The states `get` declares; absent means the issue is not found.
        states: Option<Vec<IssueState>>,
        templates: Vec<IssueTemplate>,
        /// The labels each create sent, in order: a template's labels must never appear here unrequested.
        sent_labels: Mutex<Vec<Vec<String>>>,
    }

    impl Writes {
        fn new(can_write: bool) -> Arc<Self> {
            Self::with_templates(can_write, Vec::new())
        }

        fn with_templates(can_write: bool, templates: Vec<IssueTemplate>) -> Arc<Self> {
            Arc::new(Self {
                can_write,
                creates: AtomicUsize::new(0),
                comments: AtomicUsize::new(0),
                reactions: AtomicUsize::new(0),
                edits: AtomicUsize::new(0),
                states: None,
                templates,
                sent_labels: Mutex::new(Vec::new()),
            })
        }

        /// A source whose edits are built, whose issue `7` declares an open and a closed state.
        fn editing() -> Arc<Self> {
            let mut source = Self {
                can_write: true,
                creates: AtomicUsize::new(0),
                comments: AtomicUsize::new(0),
                reactions: AtomicUsize::new(0),
                edits: AtomicUsize::new(0),
                states: None,
                templates: Vec::new(),
                sent_labels: Mutex::new(Vec::new()),
            };
            source.states = Some(vec![
                IssueState {
                    category: IssueStateCategory::Open,
                    name: "Open".into(),
                    close_reason: None,
                },
                IssueState {
                    category: IssueStateCategory::Closed,
                    name: "Closed".into(),
                    close_reason: Some(IssueCloseReason::Completed),
                },
            ]);
            Arc::new(source)
        }

        fn writes(&self) -> usize {
            self.creates.load(Ordering::SeqCst)
                + self.comments.load(Ordering::SeqCst)
                + self.reactions.load(Ordering::SeqCst)
                + self.edits.load(Ordering::SeqCst)
        }

        fn detail(&self, scope: &str, key: &str) -> IssueDetail {
            let mut summary = issue(TrackerKind::Github, key, "2026-11-24T00:00:00Z");
            summary.scope = scope.to_owned();
            IssueDetail {
                summary,
                body: String::new(),
                comments: vec![],
                linked_pull_requests: vec![],
                linked_threads: vec![],
                activity: vec![],
                reactions: None,
                states: self.states.clone(),
            }
        }
    }

    #[async_trait]
    impl IssueSource for Writes {
        async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
            Ok(ScopeList {
                issues: vec![],
                counts: None,
                next: None,
            })
        }

        async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
            if self.states.is_some() {
                return Ok(self.detail(scope, key));
            }
            Err(CoreError::NotFound(format!("issue {key}")))
        }

        fn can_write(&self) -> bool {
            self.can_write
        }

        fn can_edit(&self) -> bool {
            self.states.is_some()
        }

        async fn update(
            &self,
            scope: &str,
            key: &str,
            _edit: &IssueEdit<'_>,
        ) -> Result<IssueDetail> {
            self.edits.fetch_add(1, Ordering::SeqCst);
            Ok(self.detail(scope, key))
        }

        async fn set_state(
            &self,
            scope: &str,
            key: &str,
            _state: &str,
            _close_reason: Option<IssueCloseReason>,
        ) -> Result<IssueDetail> {
            self.edits.fetch_add(1, Ordering::SeqCst);
            Ok(self.detail(scope, key))
        }

        /// More labels and people than the 200 the route keeps, with no `truncated` of its own.
        async fn candidates(&self, _scope: &str) -> Result<IssueCandidates> {
            Ok(IssueCandidates {
                labels: (0..201)
                    .map(|n| IssueCandidateLabel {
                        name: format!("label-{n}"),
                        color: None,
                    })
                    .collect(),
                assignees: (0..201)
                    .map(|n| IssueAssigneeCandidate {
                        login: format!("user-{n}"),
                        name: None,
                        id: format!("user-{n}"),
                    })
                    .collect(),
                truncated: false,
            })
        }

        async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
            self.creates.fetch_add(1, Ordering::SeqCst);
            self.sent_labels
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(new.labels.to_vec());
            let mut summary = issue(TrackerKind::Github, "7", "2026-11-24T00:00:00Z");
            summary.scope = scope.to_owned();
            summary.title = new.title.to_owned();
            Ok(IssueDetail {
                summary,
                body: new.body.to_owned(),
                comments: vec![],
                linked_pull_requests: vec![],
                linked_threads: vec![],
                activity: vec![],
                reactions: None,
                states: None,
            })
        }

        async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
            self.comments.fetch_add(1, Ordering::SeqCst);
            Ok(IssueComment {
                id: format!("{scope} {key}"),
                author: None,
                body: body.to_owned(),
                created_at: "2026-11-24T00:00:00Z".into(),
            })
        }

        async fn templates(&self, _scope: &str) -> Result<Vec<IssueTemplate>> {
            Ok(self.templates.clone())
        }

        async fn react(
            &self,
            scope: &str,
            key: &str,
            _comment: Option<&str>,
            reaction: IssueReaction,
            on: bool,
        ) -> Result<IssueDetail> {
            self.reactions.fetch_add(1, Ordering::SeqCst);
            let mut summary = issue(TrackerKind::Github, key, "2026-11-24T00:00:00Z");
            summary.scope = scope.to_owned();
            Ok(IssueDetail {
                summary,
                body: String::new(),
                comments: vec![],
                linked_pull_requests: vec![],
                linked_threads: vec![],
                activity: vec![],
                reactions: Some(vec![orbyn_contracts::IssueReactionCount {
                    content: format!("{reaction:?}"),
                    count: u32::from(on),
                }]),
                states: None,
            })
        }
    }

    /// A world with one connected tracker and a source that counts writes. The host, scope and token are the ones
    /// each tracker's `connect` accepts (docs/issues.md, "Trackers and credentials").
    async fn connected(
        kind: TrackerKind,
        scope: &str,
        can_write: bool,
    ) -> (super::super::harness::World, Arc<Writes>) {
        let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
        w.core
            .issues
            .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
        let (host, token) = match kind {
            TrackerKind::Gitlab => (Some("https://gitlab.example.test"), Some("glpat-test")),
            TrackerKind::Forgejo => (Some("https://forgejo.example.test"), Some("fj-test")),
            TrackerKind::AzureDevops => (Some("https://dev.azure.com/acme"), Some("az-test")),
            TrackerKind::Linear => (None, Some("lin-test")),
            TrackerKind::Github => (None, None),
        };
        w.core
            .connect_issue_tracker(
                kind,
                ConnectTracker {
                    host: host.map(str::to_owned),
                    scope: Some(scope.to_owned()),
                    token: token.map(str::to_owned),
                },
            )
            .await
            .unwrap();
        let source = Writes::new(can_write);
        w.core.issues.set_source(kind, source.clone());
        (w, source)
    }

    fn create(kind: TrackerKind, scope: &str) -> CreateIssue {
        CreateIssue {
            tracker: kind,
            scope: scope.to_owned(),
            title: "Crash on start".into(),
            body: Some("It breaks.".into()),
            labels: vec!["bug".into()],
            assignees: vec!["12".into()],
            template: None,
            project_id: None,
        }
    }

    fn comment(kind: TrackerKind, scope: &str) -> CommentIssue {
        CommentIssue {
            tracker: kind,
            scope: scope.to_owned(),
            key: "7".into(),
            body: "Looks good.".into(),
        }
    }

    fn react(kind: TrackerKind, scope: &str) -> ReactIssue {
        ReactIssue {
            tracker: kind,
            scope: scope.to_owned(),
            key: "7".into(),
            comment_id: None,
            reaction: IssueReaction::Heart,
            on: true,
        }
    }

    #[tokio::test]
    async fn a_tracker_without_its_own_write_answers_422_unsupported_and_sends_nothing() {
        for (kind, scope) in [
            (TrackerKind::Gitlab, "team/app"),
            (TrackerKind::Forgejo, "team/app"),
            (TrackerKind::AzureDevops, "acme/app"),
            (TrackerKind::Linear, "ENG"),
        ] {
            let (w, source) = connected(kind, scope, false).await;
            let wanted = format!(
                "{} issue writes arrive in a later update.",
                display_name(kind)
            );
            let create = w.core.create_issue(create(kind, scope)).await.map(|_| ());
            let comment = w.core.comment_issue(comment(kind, scope)).await.map(|_| ());
            let react = w.core.react_issue(react(kind, scope)).await.map(|_| ());
            for (what, refused) in [("create", create), ("comment", comment), ("react", react)] {
                let Err(error) = refused else {
                    panic!("{kind:?} {what} answered a success");
                };
                assert_eq!(error.status(), 422, "{kind:?} {what}: {error:?}");
                assert_eq!(error.code(), "unsupported", "{kind:?} {what}");
                assert_eq!(error.public_message(), wanted, "{kind:?} {what}");
            }
            assert_eq!(source.writes(), 0, "{kind:?}: nothing reached the tracker");
        }
    }

    #[tokio::test]
    async fn a_create_checks_every_field_and_writes_one_issue() {
        let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
        let valid = create(TrackerKind::Gitlab, "team/app");
        let detail = w.core.create_issue(valid.clone()).await.unwrap();
        assert_eq!(
            (detail.summary.title.as_str(), detail.summary.scope.as_str()),
            ("Crash on start", "team/app")
        );
        assert_eq!(source.writes(), 1);
        for (what, input) in [
            (
                "an empty title",
                CreateIssue {
                    title: "   ".into(),
                    ..valid.clone()
                },
            ),
            (
                "a title with a line break",
                CreateIssue {
                    title: "one\ntwo".into(),
                    ..valid.clone()
                },
            ),
            (
                "a title over 256 characters",
                CreateIssue {
                    title: "x".repeat(257),
                    ..valid.clone()
                },
            ),
            (
                "a body over 64 KiB",
                CreateIssue {
                    body: Some("x".repeat(64 * 1024 + 1)),
                    ..valid.clone()
                },
            ),
            (
                "more than 50 labels",
                CreateIssue {
                    labels: (0..51).map(|n| format!("label-{n}")).collect(),
                    ..valid.clone()
                },
            ),
            (
                "an empty label name",
                CreateIssue {
                    labels: vec![String::new()],
                    ..valid.clone()
                },
            ),
            (
                "more than 25 assignees",
                CreateIssue {
                    assignees: (0..26).map(|n| n.to_string()).collect(),
                    ..valid.clone()
                },
            ),
            (
                "a template id",
                CreateIssue {
                    template: Some("bug".into()),
                    ..valid.clone()
                },
            ),
        ] {
            let refused = w.core.create_issue(input).await.map(|_| ());
            assert!(
                matches!(refused, Err(CoreError::Invalid(_))),
                "{what}: {refused:?}"
            );
            assert_eq!(source.writes(), 1, "{what}: nothing was written");
        }
        let template = CreateIssue {
            template: Some("bug".into()),
            ..valid.clone()
        };
        let error = w.core.create_issue(template).await.unwrap_err();
        assert_eq!(error.public_message(), "Unknown issue template.");
    }

    #[tokio::test]
    async fn a_comment_is_one_to_64_kib_and_not_blank() {
        let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
        let stored = w
            .core
            .comment_issue(comment(TrackerKind::Gitlab, "team/app"))
            .await
            .unwrap();
        assert_eq!(stored.body, "Looks good.");
        assert_eq!(source.writes(), 1);
        for (what, body) in [
            ("a blank comment", " \n\t ".to_owned()),
            ("a comment over 64 KiB", "x".repeat(64 * 1024 + 1)),
        ] {
            let refused = w
                .core
                .comment_issue(CommentIssue {
                    body,
                    ..comment(TrackerKind::Gitlab, "team/app")
                })
                .await
                .map(|_| ());
            assert!(
                matches!(refused, Err(CoreError::Invalid(_))),
                "{what}: {refused:?}"
            );
            assert_eq!(source.writes(), 1, "{what}: nothing was written");
        }
    }

    #[tokio::test]
    async fn a_reaction_takes_a_plain_comment_id_and_answers_the_issue_with_its_counts() {
        let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
        let detail = w
            .core
            .react_issue(react(TrackerKind::Gitlab, "team/app"))
            .await
            .unwrap();
        let reactions = detail.reactions.expect("the write route reports reactions");
        assert_eq!(reactions.len(), 1, "one reaction per write");
        let heart = reactions
            .iter()
            .find(|reaction| reaction.content == "Heart")
            .expect("the Heart reaction");
        assert_eq!(heart.count, 1);
        assert_eq!(source.writes(), 1);
        for comment_id in ["bad\nid".to_owned(), String::new()] {
            let refused = w
                .core
                .react_issue(ReactIssue {
                    comment_id: Some(comment_id),
                    ..react(TrackerKind::Gitlab, "team/app")
                })
                .await
                .map(|_| ());
            assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
            assert_eq!(source.writes(), 1, "a refused id wrote nothing");
        }
    }

    #[tokio::test]
    async fn a_scope_outside_the_connection_is_refused_and_nothing_is_written() {
        let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
        for (what, refused) in [
            (
                "create",
                w.core
                    .create_issue(create(TrackerKind::Gitlab, "other/repo"))
                    .await
                    .map(|_| ()),
            ),
            (
                "comment",
                w.core
                    .comment_issue(comment(TrackerKind::Gitlab, "other/repo"))
                    .await
                    .map(|_| ()),
            ),
            (
                "react",
                w.core
                    .react_issue(react(TrackerKind::Gitlab, "other/repo"))
                    .await
                    .map(|_| ()),
            ),
        ] {
            assert!(
                matches!(refused, Err(CoreError::Invalid(_))),
                "{what}: {refused:?}"
            );
        }
        assert_eq!(
            source.writes(),
            0,
            "nothing was written outside the connection"
        );
    }

    fn template(id: &str, body: &str) -> IssueTemplate {
        IssueTemplate {
            id: id.into(),
            name: format!("Template {id}"),
            description: None,
            body: body.into(),
            labels: vec![],
        }
    }

    fn labeled_template(id: &str, body: &str, labels: &[&str]) -> IssueTemplate {
        IssueTemplate {
            id: id.into(),
            name: format!("Template {id}"),
            description: None,
            body: body.into(),
            labels: labels.iter().map(|label| (*label).to_owned()).collect(),
        }
    }

    #[tokio::test]
    async fn a_template_fills_a_missing_body_and_a_given_body_wins() {
        use crate::source_control::attribution::append_body_attribution;
        let (w, _source) = connected(TrackerKind::Gitlab, "team/app", true).await;
        let source = Writes::with_templates(
            true,
            vec![labeled_template("bug", "Steps: one.", &["template-label"])],
        );
        w.core
            .issues
            .set_source(TrackerKind::Gitlab, source.clone());
        let filled = w
            .core
            .create_issue(CreateIssue {
                template: Some("bug".into()),
                body: None,
                ..create(TrackerKind::Gitlab, "team/app")
            })
            .await
            .unwrap();
        assert_eq!(filled.body, append_body_attribution("Steps: one."));
        let given = w
            .core
            .create_issue(CreateIssue {
                template: Some("bug".into()),
                body: Some("Mine.".into()),
                ..create(TrackerKind::Gitlab, "team/app")
            })
            .await
            .unwrap();
        assert_eq!(given.body, append_body_attribution("Mine."));
        assert_eq!(source.writes(), 2);
        assert_eq!(
            source.sent_labels.lock().unwrap().clone(),
            vec![vec!["bug".to_owned()], vec!["bug".to_owned()]],
            "a template fills only a missing body: its labels are never merged into the create's"
        );
    }

    #[tokio::test]
    async fn an_unknown_template_id_is_invalid_and_creates_nothing() {
        let (w, _source) = connected(TrackerKind::Gitlab, "team/app", true).await;
        let source = Writes::with_templates(true, vec![template("bug", "Body")]);
        w.core
            .issues
            .set_source(TrackerKind::Gitlab, source.clone());
        let refused = w
            .core
            .create_issue(CreateIssue {
                template: Some("missing".into()),
                ..create(TrackerKind::Gitlab, "team/app")
            })
            .await
            .map(|_| ());
        assert!(
            matches!(&refused, Err(CoreError::Invalid(message)) if message == "Unknown issue template."),
            "{refused:?}"
        );
        assert_eq!(source.writes(), 0, "an unknown template creates nothing");
        // A tracker with no templates is the same: every id is unknown.
        let source = Writes::new(true);
        w.core
            .issues
            .set_source(TrackerKind::Gitlab, source.clone());
        let refused = w
            .core
            .create_issue(CreateIssue {
                template: Some("bug".into()),
                ..create(TrackerKind::Gitlab, "team/app")
            })
            .await
            .map(|_| ());
        assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
        assert_eq!(source.writes(), 0);
    }

    /// A world whose connected tracker's source builds its edits and declares an open and a closed state. GitLab stands in for
    /// the one built tracker: connecting GitHub needs a real `gh`, and the core's rules do not depend on which tracker edits.
    async fn editing() -> (super::super::harness::World, Arc<Writes>) {
        let (w, _) = connected(TrackerKind::Gitlab, "team/app", true).await;
        let source = Writes::editing();
        w.core
            .issues
            .set_source(TrackerKind::Gitlab, source.clone());
        (w, source)
    }

    fn update(kind: TrackerKind, scope: &str) -> IssueUpdateInput {
        IssueUpdateInput {
            tracker: kind,
            scope: scope.to_owned(),
            key: "7".into(),
            title: Some("New title".into()),
            body: None,
            labels: None,
            assignees: None,
        }
    }

    #[tokio::test]
    async fn an_update_with_nothing_to_change_is_refused_and_sends_nothing() {
        let (w, source) = editing().await;
        let mut empty = update(TrackerKind::Gitlab, "team/app");
        empty.title = None;
        let error = w.core.update_issue(empty).await.map(|_| ()).unwrap_err();
        assert_eq!((error.status(), error.code()), (400, "invalid_input"));
        assert_eq!(source.writes(), 0);
        // One present field is written.
        w.core
            .update_issue(update(TrackerKind::Gitlab, "team/app"))
            .await
            .unwrap();
        assert_eq!(source.writes(), 1);
    }

    #[tokio::test]
    async fn a_tracker_without_edits_answers_422_unsupported_for_all_three_edit_calls() {
        for (kind, scope) in [
            (TrackerKind::Gitlab, "team/app"),
            (TrackerKind::Forgejo, "team/app"),
            (TrackerKind::AzureDevops, "acme/app"),
            (TrackerKind::Linear, "ENG"),
        ] {
            let (w, source) = connected(kind, scope, true).await;
            let wanted = format!(
                "{} issue edits arrive in a later update.",
                display_name(kind)
            );
            let update = w.core.update_issue(update(kind, scope)).await.map(|_| ());
            let state = w
                .core
                .set_state_issue(IssueSetStateInput {
                    tracker: kind,
                    scope: scope.to_owned(),
                    key: "7".into(),
                    state: "Open".into(),
                    close_reason: None,
                })
                .await
                .map(|_| ());
            let candidates = w.core.issue_candidates(kind, scope).await.map(|_| ());
            for (what, refused) in [
                ("update", update),
                ("state", state),
                ("candidates", candidates),
            ] {
                let Err(error) = refused else {
                    panic!("{kind:?} {what} answered a success");
                };
                assert_eq!(error.status(), 422, "{kind:?} {what}: {error:?}");
                assert_eq!(error.code(), "unsupported", "{kind:?} {what}");
                assert_eq!(error.public_message(), wanted, "{kind:?} {what}");
            }
            assert_eq!(source.writes(), 0, "{kind:?}: nothing reached the tracker");
        }
    }

    #[tokio::test]
    async fn a_close_reason_on_an_open_state_or_an_unknown_state_is_refused_before_a_write() {
        let (w, source) = editing().await;
        let state = |name: &str, reason: Option<IssueCloseReason>| IssueSetStateInput {
            tracker: TrackerKind::Gitlab,
            scope: "team/app".into(),
            key: "7".into(),
            state: name.to_owned(),
            close_reason: reason,
        };
        for (what, input) in [
            (
                "a reason on an open state",
                state("Open", Some(IssueCloseReason::NotPlanned)),
            ),
            ("a state the issue does not declare", state("Wontfix", None)),
        ] {
            let error = w.core.set_state_issue(input).await.map(|_| ()).unwrap_err();
            assert_eq!(
                (error.status(), error.code()),
                (400, "invalid_input"),
                "{what}"
            );
        }
        assert_eq!(source.writes(), 0);
        // A closed state takes a reason, and an open one none.
        w.core
            .set_state_issue(state("Closed", Some(IssueCloseReason::NotPlanned)))
            .await
            .unwrap();
        w.core.set_state_issue(state("Open", None)).await.unwrap();
        assert_eq!(source.writes(), 2);
    }

    #[tokio::test]
    async fn candidates_are_cut_to_200_of_each_and_say_so() {
        let (w, _source) = editing().await;
        let candidates = w
            .core
            .issue_candidates(TrackerKind::Gitlab, "team/app")
            .await
            .unwrap();
        assert_eq!(candidates.labels.len(), 200);
        assert_eq!(candidates.assignees.len(), 200);
        assert!(
            candidates.truncated,
            "a source that sent more than 200 is marked"
        );
    }
}

mod listing_cache {
    //! A listing kept for 30 seconds is dropped by a write in its own tracker and scope at once (docs/issues.md,
    //! "Cache"): the next listing shows the write, and a listing of another connection keeps what it cached. Each
    //! fake counts the listings it answered, so a page served from the cache is told from a page read again.

    use super::*;
    use crate::issues::{IssueEdit, NewIssue, StateFilter};
    use orbyn_contracts::{
        CommentIssue, CreateIssue, IssueCloseReason, IssueComment, IssueSetStateInput,
        IssueUpdateInput,
    };

    /// A tracker whose issues are what its own writes left there.
    struct Tracker {
        kind: TrackerKind,
        scope: String,
        issues: Mutex<Vec<IssueSummary>>,
        readings: AtomicUsize,
        /// The answer the next write gives once it has stored its change, standing in for a tracker that kept the
        /// write and then failed the read it answers with (a rate limit, a `404`, a dropped connection).
        after_write: Mutex<Option<CoreError>>,
    }

    impl Tracker {
        fn new(kind: TrackerKind, scope: &str, keys: &[&str]) -> Arc<Self> {
            Arc::new(Self {
                kind,
                scope: scope.to_owned(),
                issues: Mutex::new(
                    keys.iter()
                        .map(|key| issue(kind, key, "2026-11-01T00:00:00Z"))
                        .collect(),
                ),
                readings: AtomicUsize::new(0),
                after_write: Mutex::new(None),
            })
        }

        /// Answers the next write with `error` after storing it: the write landed and the tracker's own answer did
        /// not come back, so the answer cannot prove the tracker kept nothing.
        fn fail_the_next_answer(&self, error: CoreError) {
            *self
                .after_write
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some(error);
        }

        /// The answer one write gives instead of its stored issue, when a test armed one.
        fn answer_failure(&self) -> Option<CoreError> {
            self.after_write
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take()
        }

        /// How many listings this tracker answered.
        fn readings(&self) -> usize {
            self.readings.load(Ordering::SeqCst)
        }

        fn summary(&self, key: &str) -> IssueSummary {
            self.issues
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .iter()
                .find(|issue| issue.key == key)
                .unwrap_or_else(|| panic!("issue {key} is stored"))
                .clone()
        }

        /// What the tracker holds once a write lands: one issue changed, updated at `updated`.
        fn changed(
            &self,
            key: &str,
            updated: &str,
            change: impl FnOnce(&mut IssueSummary),
        ) -> IssueSummary {
            let mut issues = self
                .issues
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let at = issues
                .iter()
                .position(|issue| issue.key == key)
                .unwrap_or_else(|| panic!("issue {key} is stored"));
            let mut summary = issues[at].clone();
            summary.updated_at = updated.to_owned();
            change(&mut summary);
            issues[at] = summary.clone();
            summary
        }

        fn detail(&self, summary: IssueSummary) -> IssueDetail {
            IssueDetail {
                summary,
                body: String::new(),
                comments: vec![],
                activity: vec![],
                linked_pull_requests: vec![],
                linked_threads: vec![],
                reactions: None,
                states: Some(vec![
                    IssueState {
                        category: IssueStateCategory::Open,
                        name: "Open".into(),
                        close_reason: None,
                    },
                    IssueState {
                        category: IssueStateCategory::Closed,
                        name: "Closed".into(),
                        close_reason: Some(IssueCloseReason::Completed),
                    },
                ]),
            }
        }
    }

    #[async_trait]
    impl IssueSource for Tracker {
        async fn list(&self, scope: &str, query: &IssueQuery) -> Result<ScopeList> {
            self.readings.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                scope, self.scope,
                "a listing is read in its connection's scope"
            );
            let stored = self
                .issues
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let counts = IssueCounts {
                open: stored
                    .iter()
                    .filter(|issue| issue.state.category == IssueStateCategory::Open)
                    .count() as u32,
                closed: stored
                    .iter()
                    .filter(|issue| issue.state.category == IssueStateCategory::Closed)
                    .count() as u32,
            };
            let mut issues: Vec<IssueSummary> = stored
                .iter()
                .filter(|issue| match query.state {
                    StateFilter::All => true,
                    StateFilter::Open => issue.state.category == IssueStateCategory::Open,
                    StateFilter::Closed => issue.state.category == IssueStateCategory::Closed,
                })
                .cloned()
                .collect();
            issues.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            Ok(ScopeList {
                issues,
                counts: Some(counts),
                next: None,
            })
        }

        async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
            assert_eq!(scope, self.scope);
            if !self
                .issues
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .iter()
                .any(|issue| issue.key == key)
            {
                return Err(CoreError::NotFound(format!("issue {key}")));
            }
            Ok(self.detail(self.summary(key)))
        }

        fn can_write(&self) -> bool {
            true
        }

        fn can_edit(&self) -> bool {
            true
        }

        async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
            assert_eq!(scope, self.scope);
            let mut summary = issue(self.kind, "2", "2026-11-24T00:00:00Z");
            summary.scope = self.scope.clone();
            summary.title = new.title.to_owned();
            self.issues
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(summary.clone());
            Ok(self.detail(summary))
        }

        async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
            assert_eq!(scope, self.scope);
            let summary = self.changed(key, "2026-11-25T00:00:00Z", |summary| {
                summary.comment_count += 1;
            });
            Ok(IssueComment {
                id: "c1".to_owned(),
                author: None,
                body: body.to_owned(),
                created_at: summary.updated_at,
            })
        }

        async fn update(
            &self,
            scope: &str,
            key: &str,
            edit: &IssueEdit<'_>,
        ) -> Result<IssueDetail> {
            assert_eq!(scope, self.scope);
            let summary = self.changed(key, "2026-11-26T00:00:00Z", |summary| {
                if let Some(title) = edit.title {
                    summary.title = title.to_owned();
                }
            });
            match self.answer_failure() {
                Some(error) => Err(error),
                None => Ok(self.detail(summary)),
            }
        }

        async fn set_state(
            &self,
            scope: &str,
            key: &str,
            state: &str,
            close_reason: Option<IssueCloseReason>,
        ) -> Result<IssueDetail> {
            assert_eq!(scope, self.scope);
            let summary = self.changed(key, "2026-11-27T00:00:00Z", |summary| {
                summary.state = IssueState {
                    category: if state == "Closed" {
                        IssueStateCategory::Closed
                    } else {
                        IssueStateCategory::Open
                    },
                    name: state.to_owned(),
                    close_reason,
                };
            });
            match self.answer_failure() {
                Some(error) => Err(error),
                None => Ok(self.detail(summary)),
            }
        }
    }

    /// A world with GitLab and Forgejo connected in one scope each, both behind fakes that keep what a write leaves.
    async fn connected_pair() -> (super::super::harness::World, Arc<Tracker>, Arc<Tracker>) {
        let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
        w.core
            .issues
            .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
        for (kind, host) in [
            (TrackerKind::Gitlab, "https://gitlab.example.test"),
            (TrackerKind::Forgejo, "https://forgejo.example.test"),
        ] {
            w.core
                .connect_issue_tracker(
                    kind,
                    ConnectTracker {
                        host: Some(host.into()),
                        scope: Some("team/app".into()),
                        token: Some("token-test".into()),
                    },
                )
                .await
                .unwrap();
        }
        let gitlab = Tracker::new(TrackerKind::Gitlab, "team/app", &["1"]);
        let forgejo = Tracker::new(TrackerKind::Forgejo, "team/app", &[]);
        w.core
            .issues
            .set_source(TrackerKind::Gitlab, gitlab.clone());
        w.core
            .issues
            .set_source(TrackerKind::Forgejo, forgejo.clone());
        (w, gitlab, forgejo)
    }

    fn keys(list: &IssueList) -> Vec<String> {
        let mut keys = Vec::new();
        for issue in &list.issues {
            keys.push(issue.key.clone());
        }
        keys
    }

    #[tokio::test]
    async fn a_write_is_in_the_very_next_listing_and_only_its_own_scope_is_read_again() {
        let (w, gitlab, forgejo) = connected_pair().await;
        let open = IssueQuery::default();
        let closed = IssueQuery {
            state: StateFilter::Closed,
            ..IssueQuery::default()
        };
        let first = w.core.list_issues(&open).await.unwrap();
        assert_eq!(keys(&first), ["1"]);
        assert_eq!(first.counts, Some(IssueCounts { open: 1, closed: 0 }));
        // Both pages of the scope are cached before the writes, so a write that drops one of them and not the other
        // leaves an old page cached and this test sees it.
        let none_closed = w.core.list_issues(&closed).await.unwrap();
        assert!(keys(&none_closed).is_empty(), "the closed page is empty");
        assert_eq!(
            (gitlab.readings(), forgejo.readings()),
            (2, 2),
            "each connection's open and closed pages are read once"
        );

        // A create is listed at once, first because it is the newest update.
        w.core
            .create_issue(CreateIssue {
                tracker: TrackerKind::Gitlab,
                scope: "team/app".into(),
                title: "Crash on start".into(),
                body: Some("It breaks.".into()),
                labels: vec![],
                assignees: vec![],
                template: None,
                project_id: None,
            })
            .await
            .unwrap();
        let created = w.core.list_issues(&open).await.unwrap();
        assert_eq!(
            keys(&created),
            ["2", "1"],
            "the new issue is listed at once"
        );
        assert_eq!(
            created.issues.first().map(|issue| issue.title.as_str()),
            Some("Crash on start")
        );
        assert_eq!(created.counts, Some(IssueCounts { open: 2, closed: 0 }));
        assert_eq!(
            (gitlab.readings(), forgejo.readings()),
            (3, 2),
            "only the written connection was read again"
        );

        // A comment changes the comment count and the update, which reorders the page.
        w.core
            .comment_issue(CommentIssue {
                tracker: TrackerKind::Gitlab,
                scope: "team/app".into(),
                key: "1".into(),
                body: "Looks good.".into(),
            })
            .await
            .unwrap();
        let commented = w.core.list_issues(&open).await.unwrap();
        assert_eq!(
            keys(&commented),
            ["1", "2"],
            "the commented issue is the newest update"
        );
        assert_eq!(
            commented.issues.first().map(|issue| issue.comment_count),
            Some(1)
        );
        assert_eq!(gitlab.readings(), 4);

        // An edit changes a field a page carries.
        w.core
            .update_issue(IssueUpdateInput {
                tracker: TrackerKind::Gitlab,
                scope: "team/app".into(),
                key: "2".into(),
                title: Some("Crash on start, again".into()),
                body: None,
                labels: None,
                assignees: None,
            })
            .await
            .unwrap();
        let edited = w.core.list_issues(&open).await.unwrap();
        assert_eq!(keys(&edited), ["2", "1"]);
        assert_eq!(
            edited.issues.first().map(|issue| issue.title.as_str()),
            Some("Crash on start, again")
        );
        assert_eq!(gitlab.readings(), 5);

        // Both pages of the scope are cached again before the state change, so a state change that drops one of them
        // and keeps the other leaves an old page cached and this test sees it: the closed page here is empty, and a
        // stale one would keep it empty instead of showing the issue the write moves into it.
        let none_closed = w.core.list_issues(&closed).await.unwrap();
        assert!(keys(&none_closed).is_empty(), "no issue is closed yet");
        assert_eq!(gitlab.readings(), 6, "the closed page is read once");
        let sure_closed = w.core.list_issues(&closed).await.unwrap();
        assert!(keys(&sure_closed).is_empty());
        let warm = w.core.list_issues(&open).await.unwrap();
        assert_eq!(keys(&warm), ["2", "1"]);
        assert_eq!(
            gitlab.readings(),
            6,
            "both pages are cached before the write, so neither is read again yet"
        );

        // A state change moves the issue to the closed page, and the counts follow.
        w.core
            .set_state_issue(IssueSetStateInput {
                tracker: TrackerKind::Gitlab,
                scope: "team/app".into(),
                key: "2".into(),
                state: "Closed".into(),
                close_reason: None,
            })
            .await
            .unwrap();
        let open = w.core.list_issues(&open).await.unwrap();
        assert_eq!(keys(&open), ["1"], "a closed issue leaves the open page");
        assert_eq!(open.counts, Some(IssueCounts { open: 1, closed: 1 }));
        let closed_page = w.core.list_issues(&closed).await.unwrap();
        assert_eq!(
            keys(&closed_page),
            ["2"],
            "the closed page holds it at once, not the empty page cached before the write"
        );
        assert_eq!(
            (gitlab.readings(), forgejo.readings()),
            (8, 2),
            "both pages of the written connection's scope are read again, whatever their state filter; the other \
             connection's pages were cached before the write and stay"
        );
    }

    #[tokio::test]
    async fn a_write_that_landed_but_whose_answer_failed_still_shows_in_the_very_next_listing() {
        let (w, gitlab, forgejo) = connected_pair().await;
        let open = IssueQuery::default();
        let first = w.core.list_issues(&open).await.unwrap();
        assert_eq!(keys(&first), ["1"]);
        assert_eq!(
            (gitlab.readings(), forgejo.readings()),
            (1, 1),
            "one page of each connection is cached"
        );

        // The write is stored, and the read that answers it fails: nothing in that answer proves the tracker kept
        // nothing, so the page cached before it must not answer the next listing.
        gitlab.fail_the_next_answer(CoreError::NotFound("issue 1".into()));
        let written = w
            .core
            .update_issue(IssueUpdateInput {
                tracker: TrackerKind::Gitlab,
                scope: "team/app".into(),
                key: "1".into(),
                title: Some("Crash on start, renamed".into()),
                body: None,
                labels: None,
                assignees: None,
            })
            .await;
        assert!(
            written.is_err(),
            "an answer that does not prove the write failed is still reported"
        );
        let next = w.core.list_issues(&open).await.unwrap();
        assert_eq!(
            next.issues.first().map(|issue| issue.title.as_str()),
            Some("Crash on start, renamed"),
            "a write that landed shows in the very next listing even when its own answer failed"
        );
        assert_eq!(
            gitlab.readings(),
            2,
            "the written scope's page is read again, not served from the cache"
        );
        assert_eq!(forgejo.readings(), 1, "the other connection keeps its page");
    }
}

mod binding {
    //! The project-to-tracker binding through a real core: two names stored, one audit row with ids and names only,
    //! an idempotent unbind, and the connection and scope checks (docs/issues.md, "… bindProject").

    use super::*;
    use orbyn_contracts::{ProjectIssueTracker, SetProjectIssueTracker};

    async fn project_world() -> (super::super::harness::World, String) {
        let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
        let project = w
            .core
            .store
            .list_projects()
            .unwrap()
            .into_iter()
            .next()
            .expect("the harness registers one project");
        (w, project.id)
    }

    fn request(tracker: TrackerKind, scope: &str) -> SetProjectIssueTracker {
        SetProjectIssueTracker {
            tracker: Some(tracker),
            scope: Some(scope.into()),
        }
    }

    async fn connect(w: &super::super::harness::World) {
        w.core
            .issues
            .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
        w.core
            .connect_issue_tracker(
                TrackerKind::Gitlab,
                ConnectTracker {
                    host: Some("https://gitlab.example.test".into()),
                    scope: Some("team/app".into()),
                    token: Some("glpat-test".into()),
                },
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_connected_scope_is_stored_answered_and_unbound_idempotently() {
        let (w, project) = project_world().await;
        connect(&w).await;
        let bound = w
            .core
            .bind_project_issue_tracker(&project, request(TrackerKind::Gitlab, "team/app"))
            .await
            .unwrap();
        assert_eq!(
            bound,
            Some(ProjectIssueTracker {
                tracker: TrackerKind::Gitlab,
                scope: "team/app".into(),
            })
        );
        let stored = w.core.store.project_issue_tracker(&project).unwrap();
        assert_eq!(
            stored
                .as_ref()
                .map(|row| (row.tracker.as_str(), row.scope.as_str())),
            Some(("gitlab", "team/app")),
            "the two names are stored, nothing else"
        );
        let audit = w.core.audit_events(None, 50).unwrap();
        let rows: Vec<_> = audit
            .iter()
            .filter(|event| event.action == "issues.project.bind")
            .collect();
        assert_eq!(rows.len(), 1, "one audit row");
        let row = rows.first().expect("the one audit row");
        assert_eq!(row.target, project);
        assert_eq!(
            row.detail,
            serde_json::json!({ "project": project, "tracker": "gitlab", "scope": "team/app" })
        );
        // Unbinding is idempotent: the desired end state is "no binding".
        let unbound = w
            .core
            .bind_project_issue_tracker(
                &project,
                SetProjectIssueTracker {
                    tracker: None,
                    scope: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(unbound, None);
        assert!(
            w.core
                .store
                .project_issue_tracker(&project)
                .unwrap()
                .is_none()
        );
        let again = w
            .core
            .bind_project_issue_tracker(
                &project,
                SetProjectIssueTracker {
                    tracker: None,
                    scope: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(again, None, "a second unbind is the same end state");
    }

    #[tokio::test]
    async fn an_unconnected_tracker_or_a_foreign_scope_is_invalid_and_stores_nothing() {
        let (w, project) = project_world().await;
        let unconnected = w
            .core
            .bind_project_issue_tracker(&project, request(TrackerKind::Forgejo, "grp/proj"))
            .await;
        assert!(
            matches!(unconnected, Err(CoreError::Invalid(_))),
            "{unconnected:?}"
        );
        connect(&w).await;
        let foreign = w
            .core
            .bind_project_issue_tracker(&project, request(TrackerKind::Gitlab, "other/repo"))
            .await;
        assert!(matches!(foreign, Err(CoreError::Invalid(_))), "{foreign:?}");
        assert!(
            w.core
                .store
                .project_issue_tracker(&project)
                .unwrap()
                .is_none()
        );
        assert!(
            !w.core
                .audit_events(None, 50)
                .unwrap()
                .iter()
                .any(|event| event.action == "issues.project.bind"),
            "a refused binding writes no audit row"
        );
    }

    #[tokio::test]
    async fn a_scope_outside_the_size_and_control_character_rules_is_invalid_and_stores_nothing() {
        let (w, project) = project_world().await;
        connect(&w).await;
        for scope in ["x".repeat(201), "team/app\u{7}".to_owned()] {
            let refused = w
                .core
                .bind_project_issue_tracker(
                    &project,
                    SetProjectIssueTracker {
                        tracker: Some(TrackerKind::Gitlab),
                        scope: Some(scope),
                    },
                )
                .await;
            assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
        }
        assert!(
            w.core
                .store
                .project_issue_tracker(&project)
                .unwrap()
                .is_none()
        );
        assert!(
            !w.core
                .audit_events(None, 50)
                .unwrap()
                .iter()
                .any(|event| event.action == "issues.project.bind"),
            "nothing was audited"
        );
    }

    #[tokio::test]
    async fn a_tracker_whose_stored_scope_matches_is_still_refused_when_not_connected() {
        let (w, project) = project_world().await;
        // A connection with the right scope but no usable credential: the scope check would pass, so only the
        // connected-tracker check can refuse this.
        w.core
            .store
            .put_tracker(
                &TrackerConnection {
                    tracker: TrackerKind::Gitlab,
                    host: Some("https://gitlab.example.test".into()),
                    scopes: vec!["team/app".into()],
                },
                "2026-11-25T00:00:00Z",
            )
            .unwrap();
        let refused = w
            .core
            .bind_project_issue_tracker(&project, request(TrackerKind::Gitlab, "team/app"))
            .await
            .map(|_| ());
        match refused {
            Err(CoreError::Invalid(message)) => {
                assert!(message.contains("not connected"), "{message}")
            }
            other => {
                panic!("an unconnected tracker is refused before its scope is read: {other:?}")
            }
        }
        // A forge whose scope no remote names is the same refusal, not a scope refusal.
        let azure = w
            .core
            .bind_project_issue_tracker(&project, request(TrackerKind::AzureDevops, "org/proj"))
            .await
            .map(|_| ());
        match azure {
            Err(CoreError::Invalid(message)) => {
                assert!(
                    message.contains("Azure DevOps is not connected"),
                    "{message}"
                )
            }
            other => panic!("an unconnected forge is refused: {other:?}"),
        }
        assert!(
            w.core
                .store
                .project_issue_tracker(&project)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn an_audit_failure_leaves_no_binding() {
        let (w, project) = project_world().await;
        connect(&w).await;
        rusqlite::Connection::open(w._dir.path().join("data/orbyn.sqlite3"))
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER refuse_binding_audit BEFORE INSERT ON audit_events
                 WHEN NEW.action = 'issues.project.bind'
                 BEGIN SELECT RAISE(ABORT, 'binding audit unavailable'); END;",
            )
            .unwrap();
        let refused = w
            .core
            .bind_project_issue_tracker(&project, request(TrackerKind::Gitlab, "team/app"))
            .await;
        assert!(
            refused.is_err(),
            "the audit refusal fails the bind: {refused:?}"
        );
        assert!(
            w.core
                .store
                .project_issue_tracker(&project)
                .unwrap()
                .is_none(),
            "the audit row is written before the binding, so a failed audit leaves none"
        );
    }

    #[tokio::test]
    async fn an_unknown_project_and_an_unbind_with_a_scope_are_refused() {
        let (w, project) = project_world().await;
        let missing = w
            .core
            .bind_project_issue_tracker("not-a-project", request(TrackerKind::Gitlab, "team/app"))
            .await;
        assert!(
            matches!(missing, Err(CoreError::NotFound(_))),
            "{missing:?}"
        );
        connect(&w).await;
        let scoped_unbind = w
            .core
            .bind_project_issue_tracker(
                &project,
                SetProjectIssueTracker {
                    tracker: None,
                    scope: Some("team/app".into()),
                },
            )
            .await;
        assert!(
            matches!(scoped_unbind, Err(CoreError::Invalid(_))),
            "{scoped_unbind:?}"
        );
    }
}
