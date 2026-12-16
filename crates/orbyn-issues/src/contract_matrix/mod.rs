//! Shared transport, security, error-mapping, size-cap, redirect, truncation, URL-trust, and
//! prompt-injection framing contract matrix across GitLab, Forgejo, and Linear.

use super::fake_http::{Reply, Seen, Server};
use super::forgejo::Forgejo;
use super::gitlab::GitLab;
use super::linear::Linear;
use super::{IssueQuery, IssueSource};
use orbyn_util::error::CoreError;
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

const TOKEN: &str = "tracker-SECRET-contract-token";
const MAX_RESPONSE: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
enum Tracker {
    Gitlab,
    Forgejo,
    Linear,
}

const ALL: [Tracker; 3] = [Tracker::Gitlab, Tracker::Forgejo, Tracker::Linear];

fn base_of(req: &Seen) -> String {
    format!("http://{}", req.header("host").unwrap_or_default())
}

fn linear_query(req: &Seen) -> String {
    req.json()
        .and_then(|b| b.get("query").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
}

fn issue_row(tracker: Tracker, base: &str, id: u64) -> Value {
    match tracker {
        Tracker::Gitlab => json!({
            "iid": id, "title": format!("Issue {id}"), "state": "opened",
            "web_url": format!("{base}/grp/proj/-/issues/{id}"),
            "created_at": "2026-11-01T00:00:00Z", "updated_at": "2026-11-02T00:00:00Z",
            "labels": [], "assignees": [], "author": { "username": "ann" },
            "user_notes_count": 0, "description": "Body"
        }),
        Tracker::Forgejo => json!({
            "number": id, "title": format!("Issue {id}"), "state": "open",
            "html_url": format!("{base}/grp/proj/issues/{id}"),
            "created_at": "2026-11-01T00:00:00Z", "updated_at": "2026-11-02T00:00:00Z",
            "labels": [], "assignees": [], "user": { "login": "ann" },
            "comments": 0, "body": "Body"
        }),
        Tracker::Linear => json!({
            "identifier": format!("ENG-{id}"), "title": format!("Issue ENG-{id}"),
            "description": "Body", "url": format!("https://linear.app/orbyn/issue/ENG-{id}"),
            "createdAt": "2026-11-01T00:00:00Z", "updatedAt": "2026-11-02T00:00:00Z",
            "completedAt": null, "canceledAt": null,
            "state": { "name": "Todo", "type": "unstarted" },
            "creator": { "name": "ann", "displayName": "Ann" },
            "assignee": { "name": "bo", "displayName": "Bo" },
            "labels": { "nodes": [] }
        }),
    }
}

fn linear_list(nodes: Vec<Value>) -> Reply {
    Reply::json(&json!({
        "data": { "issues": { "nodes": nodes, "pageInfo": { "hasNextPage": false, "endCursor": null } } }
    }))
}

fn linear_detail(mut issue: Value, comments: Vec<Value>) -> Reply {
    issue["comments"] = json!({ "nodes": comments });
    Reply::json(&json!({ "data": { "issue": issue } }))
}

fn assert_no_leak(err: &CoreError, forbidden: &[&str], ctx: &str) {
    for text in [err.to_string(), err.public_message(), format!("{err:?}")] {
        for word in forbidden {
            assert!(!text.contains(word), "{ctx}: leaked {word:?} in {text}");
        }
    }
}

fn assert_unavailable(err: &CoreError, expected: &str, ctx: &str) {
    assert!(
        matches!(err, CoreError::TrackerUnavailable(m) if m == expected),
        "{ctx}: expected {expected:?}, got {err:?}"
    );
}

fn assert_rate_limited(err: &CoreError, needle: &str, ctx: &str) {
    assert!(
        matches!(err, CoreError::TrackerRateLimited(m) if m.contains(needle) && !m.contains("raw-tracker-text")),
        "{ctx}: expected {needle:?}, got {err:?}"
    );
}

impl Tracker {
    fn name(self) -> &'static str {
        match self {
            Self::Gitlab => "GitLab",
            Self::Forgejo => "Forgejo",
            Self::Linear => "Linear",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Linear => "ENG",
            _ => "grp/proj",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Linear => "ENG-1",
            _ => "1",
        }
    }

    fn scope_noun(self) -> &'static str {
        match self {
            Self::Gitlab => "project",
            Self::Forgejo => "repository",
            Self::Linear => "team",
        }
    }

    fn new_host(self, host: &str) -> orbyn_util::error::Result<()> {
        let token = Zeroizing::new(TOKEN.to_owned());
        match self {
            Self::Gitlab => GitLab::new(host, token).map(|_| ()),
            Self::Forgejo => Forgejo::new(host, token).map(|_| ()),
            Self::Linear => Linear::new(host, token).map(|_| ()),
        }
    }

    fn reader(self, base: &str, timeout: Duration) -> Box<dyn IssueSource> {
        match self {
            Self::Gitlab => Box::new(GitLab::for_test(base, TOKEN, timeout)),
            Self::Forgejo => Box::new(Forgejo::for_test(base, TOKEN, timeout)),
            Self::Linear => Box::new(Linear::for_test(base, TOKEN, timeout)),
        }
    }

    fn default_reader(self, base: &str) -> Box<dyn IssueSource> {
        self.reader(base, Duration::from_secs(5))
    }

    fn debug_str(self, base: &str) -> String {
        let t = Duration::from_secs(5);
        match self {
            Self::Gitlab => format!("{:?}", GitLab::for_test(base, TOKEN, t)),
            Self::Forgejo => format!("{:?}", Forgejo::for_test(base, TOKEN, t)),
            Self::Linear => format!("{:?}", Linear::for_test(base, TOKEN, t)),
        }
    }

    async fn list_error(self, reply: impl Fn() -> Reply + Send + Sync + 'static) -> CoreError {
        let server = Server::start(move |_| reply()).await;
        self.default_reader(&server.base)
            .list(self.scope(), &IssueQuery::default())
            .await
            .map(|_| ())
            .unwrap_err()
    }

    async fn ok_server(self) -> Server {
        Server::start(move |req| {
            let base = base_of(req);
            match self {
                Self::Gitlab if req.path().ends_with("/notes") => Reply::json(&json!([])),
                Self::Forgejo if req.path().ends_with("/comments") => Reply::json(&json!([])),
                Self::Gitlab | Self::Forgejo if req.path().ends_with("/issues") => {
                    Reply::json(&json!([issue_row(self, &base, 1)]))
                }
                Self::Gitlab | Self::Forgejo => Reply::json(&issue_row(self, &base, 1)),
                Self::Linear if linear_query(req).contains("query OrbynIssue(") => {
                    linear_detail(issue_row(self, &base, 1), vec![])
                }
                Self::Linear => linear_list(vec![issue_row(self, &base, 1)]),
            }
        })
        .await
    }

    fn assert_token_placement(self, seen: &Seen) {
        let fj = format!("token {TOKEN}");
        let (hdr, val, other) = match self {
            Self::Gitlab => ("private-token", TOKEN, Some("authorization")),
            Self::Forgejo => ("authorization", fj.as_str(), Some("private-token")),
            Self::Linear => ("authorization", TOKEN, None),
        };
        assert_eq!(seen.header(hdr), Some(val), "{self:?}");
        if let Some(forbidden) = other {
            assert!(seen.header(forbidden).is_none(), "{self:?}: {seen:?}");
        }
        if matches!(self, Self::Linear) {
            assert!(!val.starts_with("Bearer ") && !seen.body.contains(TOKEN));
        }
        assert!(!seen.line.contains(TOKEN) && !seen.target.contains(TOKEN));
        for (name, value) in &seen.headers {
            assert!(name == hdr || !value.contains(TOKEN), "{self:?}: {name}");
        }
    }

    fn canonical_url(self, base: &str) -> String {
        match self {
            Self::Gitlab => format!("{base}/grp/proj/-/issues/1"),
            Self::Forgejo => format!("{base}/grp/proj/issues/1"),
            Self::Linear => "https://linear.app/issue/ENG-1".into(),
        }
    }
}

#[test]
fn a_host_that_is_not_https_is_refused_before_anything_is_sent() {
    let cases: &[(Tracker, &str, &[&str])] = &[
        (
            Tracker::Gitlab,
            "https://gitlab.example.com/",
            &[
                "http://gitlab.example.com",
                "https://user:pw@gitlab.example.com",
                "gitlab.example.com",
                "https://gitlab.example.com?x=1",
                "",
            ],
        ),
        (
            Tracker::Forgejo,
            "https://forgejo.example.com/",
            &[
                "http://forgejo.example.com",
                "https://user:pw@forgejo.example.com",
                "forgejo.example.com",
                "https://forgejo.example.com?x=1",
                "",
            ],
        ),
        (
            Tracker::Linear,
            "https://api.linear.app/",
            &[
                "http://api.linear.app",
                "https://user:pw@api.linear.app",
                "api.linear.app",
                "https://api.linear.app?x=1",
                "https://api.linear.app/#frag",
                "https://evil.example",
                "https://linear.app",
                "https://api.linear.app.evil.com",
                "",
            ],
        ),
    ];
    for &(tracker, good, bads) in cases {
        for bad in bads {
            let err = tracker.new_host(bad);
            assert!(
                matches!(err, Err(CoreError::Invalid(_))),
                "{tracker:?} {bad:?}: {err:?}"
            );
        }
        assert!(tracker.new_host(good).is_ok(), "{tracker:?} {good:?}");
    }
}

#[tokio::test]
async fn the_token_travels_only_in_its_header_and_never_in_a_log_or_an_error() {
    for tracker in ALL {
        let server = tracker.ok_server().await;
        let src = tracker.default_reader(&server.base);
        src.list(tracker.scope(), &IssueQuery::default())
            .await
            .unwrap();
        src.get(tracker.scope(), tracker.key()).await.unwrap();
        assert!(!server.seen().is_empty(), "{tracker:?}");
        for seen in server.seen() {
            tracker.assert_token_placement(&seen);
        }
        assert!(
            !tracker.debug_str(&server.base).contains("SECRET"),
            "{tracker:?}"
        );
        for code in [400, 401, 403, 404, 429, 500, 502] {
            let err = tracker
                .list_error(move || {
                    Reply::raw(
                        code,
                        format!(r#"{{"message":"bad token {TOKEN}"}}"#).into_bytes(),
                    )
                })
                .await;
            assert_no_leak(
                &err,
                &["SECRET", "bad token"],
                &format!("{tracker:?} {code}"),
            );
        }
    }
}

#[tokio::test]
async fn each_http_failure_maps_to_the_contracts_code_with_fixed_copy() {
    for tracker in ALL {
        let name = tracker.name();
        let e401 = format!("{name} did not accept the saved token. Connect again with a new one.");
        let e403 = format!("{name} refused access to this {}.", tracker.scope_noun());
        let unavail = format!("{name} did not answer.");
        let unreadable = format!("{name} answered something unreadable.");

        let err = tracker.list_error(|| Reply::status(401)).await;
        assert!(
            matches!(err, CoreError::TrackerNotConnected(m) if m == e401),
            "{tracker:?}"
        );
        let err = tracker.list_error(|| Reply::status(403)).await;
        assert!(
            matches!(err, CoreError::TrackerForbidden(m) if m == e403),
            "{tracker:?}"
        );
        let err = tracker.list_error(|| Reply::status(404)).await;
        assert!(matches!(err, CoreError::NotFound(_)), "{tracker:?}");
        for code in [400, 500, 502, 503] {
            let err = tracker.list_error(move || Reply::status(code)).await;
            assert_unavailable(&err, &unavail, &format!("{tracker:?} {code}"));
        }
        let srv = Server::start(|_| Reply::status(404)).await;
        let missing = tracker
            .default_reader(&srv.base)
            .get(tracker.scope(), tracker.key())
            .await;
        assert!(
            matches!(missing, Err(CoreError::NotFound(_))),
            "{tracker:?}"
        );

        for body in ["not json", r#"{"items":["#] {
            let bytes = body.as_bytes().to_vec();
            let srv = Server::start(move |_| Reply::raw(200, bytes.clone())).await;
            let src = tracker.default_reader(&srv.base);
            let e_list = src
                .list(tracker.scope(), &IssueQuery::default())
                .await
                .map(|_| ())
                .unwrap_err();
            let e_get = src
                .get(tracker.scope(), tracker.key())
                .await
                .map(|_| ())
                .unwrap_err();
            for err in [e_list, e_get] {
                assert_unavailable(&err, &unreadable, &format!("{tracker:?} {body}"));
                assert_no_leak(&err, &[body, TOKEN], &format!("{tracker:?}"));
            }
        }
        let wrong_json = if matches!(tracker, Tracker::Linear) {
            json!({ "errors": "no" })
        } else {
            json!({ "not": "a list" })
        };
        let srv = Server::start(move |_| Reply::json(&wrong_json)).await;
        let err = tracker
            .default_reader(&srv.base)
            .list(tracker.scope(), &IssueQuery::default())
            .await;
        assert!(
            matches!(err, Err(CoreError::TrackerUnavailable(_))),
            "{tracker:?}"
        );
    }
}

#[tokio::test]
async fn a_rate_limit_says_when_to_try_again_when_the_tracker_said_so() {
    for tracker in ALL {
        let wait = tracker
            .list_error(|| Reply::status(429).header("retry-after", "42"))
            .await;
        assert_rate_limited(&wait, "42 seconds", &format!("{tracker:?} 42"));
        let unknown = tracker.list_error(|| Reply::status(429)).await;
        assert_rate_limited(&unknown, "in a minute", &format!("{tracker:?} none"));
        for bad in ["soon", "Wed, 21 Oct 2026 07:28:00 GMT"] {
            let junk = tracker
                .list_error(move || Reply::status(429).header("retry-after", bad))
                .await;
            assert_rate_limited(&junk, "in a minute", &format!("{tracker:?} {bad}"));
        }
    }
    let gl_reset = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 300;
    let gl = Tracker::Gitlab
        .list_error(move || Reply::status(429).header("ratelimit-reset", &gl_reset.to_string()))
        .await;
    assert_rate_limited(&gl, "5 minutes", "gitlab reset");
    let lin_reset = (orbyn_util::util::unix_now_ms() + 60 * 60 * 1000).to_string();
    let lin = Tracker::Linear
        .list_error(move || Reply::status(429).header("x-ratelimit-requests-reset", &lin_reset))
        .await;
    assert_rate_limited(&lin, "in 60 minutes", "linear reset");
}

#[tokio::test]
async fn a_tracker_that_never_answers_times_out_with_fixed_copy() {
    for tracker in ALL {
        let srv = Server::start(|_| Reply::hang()).await;
        let started = Instant::now();
        let err = tracker
            .reader(&srv.base, Duration::from_millis(200))
            .list(tracker.scope(), &IssueQuery::default())
            .await
            .map(|_| ())
            .unwrap_err();
        assert_unavailable(
            &err,
            &format!("{} did not answer.", tracker.name()),
            &format!("{tracker:?}"),
        );
        assert!(started.elapsed() < Duration::from_secs(5), "{tracker:?}");
    }
}

#[tokio::test]
async fn an_answer_over_the_size_cap_is_refused_sized_or_not() {
    let big = vec![b'a'; MAX_RESPONSE + 1];
    for tracker in ALL {
        let expected = format!("{} answered more than we read.", tracker.name());
        for unsized_body in [false, true] {
            let body = big.clone();
            let err = tracker
                .list_error(move || {
                    let r = Reply::raw(200, body.clone());
                    if unsized_body { r.unsized_body() } else { r }
                })
                .await;
            assert_unavailable(
                &err,
                &expected,
                &format!("{tracker:?} list unsized={unsized_body}"),
            );
        }
        let body = big.clone();
        let srv = Server::start(move |_| Reply::raw(200, body.clone())).await;
        let err = tracker
            .default_reader(&srv.base)
            .get(tracker.scope(), tracker.key())
            .await
            .map(|_| ())
            .unwrap_err();
        assert_unavailable(&err, &expected, &format!("{tracker:?} detail"));
    }
}

#[tokio::test]
async fn a_redirect_to_another_host_is_refused_and_never_followed() {
    for tracker in ALL {
        let elsewhere = tracker.ok_server().await;
        let (status, path) = match tracker {
            Tracker::Gitlab => (302, "/api/v4/projects/grp%2Fproj/issues"),
            Tracker::Forgejo => (302, "/api/v1/repos/grp/proj/issues"),
            Tracker::Linear => (307, "/graphql"),
        };
        let target = format!("{}{path}", elsewhere.base);
        let srv =
            Server::start(move |_| Reply::raw(status, Vec::new()).header("location", &target))
                .await;
        let err = tracker
            .default_reader(&srv.base)
            .list(tracker.scope(), &IssueQuery::default())
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(err, CoreError::TrackerUnavailable(_)),
            "{tracker:?}: {err:?}"
        );
        assert!(
            elsewhere.seen().is_empty(),
            "{tracker:?}: the other host saw nothing"
        );
    }
}

#[tokio::test]
async fn a_redirect_inside_the_same_host_is_followed_with_the_header() {
    for tracker in ALL {
        let status = if matches!(tracker, Tracker::Linear) {
            307
        } else {
            301
        };
        let srv = Server::start(move |req| {
            if req.target.contains("moved=1") {
                match tracker {
                    Tracker::Linear => linear_list(vec![issue_row(tracker, &base_of(req), 1)]),
                    _ => Reply::json(&json!([issue_row(tracker, &base_of(req), 1)])),
                }
            } else {
                let sep = if req.target.contains('?') { '&' } else { '?' };
                Reply::raw(status, Vec::new()).header(
                    "location",
                    &format!("{}{}{sep}moved=1", base_of(req), req.target),
                )
            }
        })
        .await;
        let page = tracker
            .default_reader(&srv.base)
            .list(tracker.scope(), &IssueQuery::default())
            .await
            .unwrap();
        assert_eq!(page.issues.len(), 1, "{tracker:?}");
        let moved: Vec<_> = srv
            .seen()
            .into_iter()
            .filter(|r| r.target.contains("moved=1"))
            .collect();
        assert!(!moved.is_empty(), "{tracker:?}");
        moved
            .iter()
            .for_each(|req| tracker.assert_token_placement(req));
    }
}

mod framing;
