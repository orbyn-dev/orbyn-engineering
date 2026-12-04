//! The GitLab issue activity: the close and reopen events of `resource_state_events`, read beside the detail against
//! a local fake server (docs/issues.md). GitLab lists the events oldest first whatever `sort` says, so the fake does too.

use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;
use std::time::Duration;

fn reader(server: &Server) -> GitLab {
    GitLab::for_test(
        &server.base,
        "glpat-SECRET-token-123",
        Duration::from_secs(5),
    )
}

fn event(state: &str, at: &str, user: Option<&str>) -> Value {
    json!({
        "id": 1, "resource_type": "Issue", "state": state, "created_at": at,
        "user": user.map(|login| json!({ "username": login })),
    })
}

/// Event `n` of a long history: a close when even, a reopen when odd, at minute `n`.
fn nth(n: usize) -> Value {
    event(
        if n.is_multiple_of(2) {
            "closed"
        } else {
            "reopened"
        },
        &format!("2026-11-01T{:02}:{:02}:00Z", n / 60, n % 60),
        Some("ann"),
    )
}

fn issue(base: &str) -> Value {
    json!({
        "iid": 5, "id": 9005, "title": "Issue 5", "state": "closed",
        "web_url": format!("{base}/grp/proj/-/issues/5"),
        "author": { "username": "ann" }, "created_at": "2026-11-01T00:00:00Z",
        "updated_at": "2026-11-02T00:00:00Z", "closed_at": "2026-11-02T00:00:00Z", "assignees": [],
        "labels": [], "user_notes_count": 0, "description": "Body"
    })
}

/// A server whose `resource_state_events` answers come from `events` for the page asked.
async fn answering(
    events: impl Fn(&crate::issues::fake_http::Seen) -> Reply + Send + Sync + 'static,
) -> Server {
    Server::start(move |req| {
        let base = format!("http://{}", req.header("host").unwrap_or_default());
        let path = req.path();
        if path.ends_with("/resource_state_events") {
            return events(req);
        }
        if path.ends_with("/notes") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base))
    })
    .await
}

/// A server holding `all` events, oldest first, paged at the `per_page` asked, saying how many pages there are.
async fn paging(all: Vec<Value>) -> Server {
    answering(move |req| {
        let per_page: usize = req
            .param("per_page")
            .and_then(|value| value.parse().ok())
            .unwrap_or(20);
        let page: usize = req
            .param("page")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1);
        let start = (page - 1) * per_page;
        let end = (start + per_page).min(all.len());
        Reply::json(&Value::Array(all[start.min(end)..end].to_vec())).header(
            "x-total-pages",
            &all.len().div_ceil(per_page).max(1).to_string(),
        )
    })
    .await
}

fn requested_pages(server: &Server) -> Vec<String> {
    server
        .seen()
        .iter()
        .filter(|req| req.path().ends_with("/resource_state_events"))
        .filter_map(|req| req.param("page"))
        .collect()
}

#[tokio::test]
async fn a_close_and_a_reopen_are_the_activity_oldest_first() {
    let server = paging(vec![
        event("closed", "2026-11-02T00:00:00Z", Some("ann")),
        event("merged", "2026-11-02T12:00:00Z", Some("bo")),
        event("reopened", "2026-11-03T00:00:00Z", None),
        event("closed", "2026-11-04T00:00:00Z", Some("bo")),
    ])
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    let kinds: Vec<_> = detail
        .activity
        .iter()
        .map(|one| {
            (
                one.kind,
                one.at.as_str(),
                one.actor.as_ref().map(|a| a.login.as_str()),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            (
                IssueActivityKind::Closed,
                "2026-11-02T00:00:00Z",
                Some("ann")
            ),
            (IssueActivityKind::Reopened, "2026-11-03T00:00:00Z", None),
            (
                IssueActivityKind::Closed,
                "2026-11-04T00:00:00Z",
                Some("bo")
            ),
        ]
    );
    // GitLab keeps no reason for a close, so none is invented.
    assert!(detail.activity.iter().all(|one| one.close_reason.is_none()));
}

#[tokio::test]
async fn a_long_history_is_read_from_its_last_page_for_the_newest_fifty() {
    // 250 events, 100 a page: 3 pages. The newest 50 are the last page's; the middle page is never read.
    let server = paging((0..250).map(nth).collect()).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[0].at, "2026-11-01T03:20:00Z");
    assert_eq!(detail.activity[49].at, "2026-11-01T04:09:00Z");
    assert_eq!(requested_pages(&server), vec!["1", "3"]);
}

#[tokio::test]
async fn a_short_last_page_is_topped_up_from_the_page_before_it() {
    // 105 events: the last page holds 5, so the 45 before them come from page 1.
    let server = paging((0..105).map(nth).collect()).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[0].at, "2026-11-01T00:55:00Z");
    assert_eq!(detail.activity[49].at, "2026-11-01T01:44:00Z");
    assert_eq!(requested_pages(&server), vec!["1", "2"]);
}

#[tokio::test]
async fn an_event_nothing_dates_and_an_event_of_another_resource_are_not_shown() {
    let mut other = event("closed", "2026-11-02T00:00:00Z", Some("ann"));
    other["resource_type"] = json!("MergeRequest");
    let server = paging(vec![event("closed", "", Some("ann")), other]).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert!(detail.activity.is_empty());
}

#[tokio::test]
async fn a_full_page_with_no_page_count_leaves_the_newest_events_unknown() {
    // Without X-Total-Pages the end of a history longer than one page cannot be found.
    let all: Vec<Value> = (0..100).map(nth).collect();
    let server = answering(move |_| Reply::json(&Value::Array(all.clone()))).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert!(detail.activity.is_empty());
}

#[tokio::test]
async fn a_timeline_gitlab_will_not_answer_leaves_the_issue_shown_with_no_event() {
    for reply in [
        (403, b"{}".to_vec()),
        (200, b"not json".to_vec()),
        (200, br#"{"message":"an object, not a list"}"#.to_vec()),
    ] {
        let server = answering(move |_| Reply::raw(reply.0, reply.1.clone())).await;
        let detail = reader(&server).get("grp/proj", "5").await.unwrap();
        assert_eq!(detail.summary.key, "5");
        assert!(detail.activity.is_empty());
    }
}
