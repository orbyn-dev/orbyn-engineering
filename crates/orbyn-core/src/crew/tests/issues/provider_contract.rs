use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use orbyn_contracts::{ConnectTracker, IssueKey, TrackerKind};
use serde_json::{Value, json};

use super::connections::failure;
use super::support::{Memory, connect};
use crate::app::Core;
use crate::credentials::Credentials;
use crate::crew::tests::support::harness::{Turn, World, world};
use crate::error::{CoreError, Result};
use crate::issues::fake_http::{Reply, Seen, Server};
use crate::issues::{Azure, Forgejo, GitLab, IssueQuery, IssueSource};
use crate::store::TrackerConnection;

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

async fn connected_linear(server: &Server, scope: Option<&str>) -> World {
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

    async fn connected(self, server: &Server) -> World {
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
