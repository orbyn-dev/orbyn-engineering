//! The Forgejo issue activity: the close and reopen entries of the issue `timeline`, read beside the detail against
//! a local fake server (docs/issues.md).

use super::tests::{base_of, issue, reader};
use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;

fn entry(kind: &str, at: &str, user: Option<&str>) -> Value {
    json!({
        "id": 1, "type": kind, "created_at": at,
        "user": user.map(|login| json!({ "login": login })),
    })
}

/// A detail server whose timeline answers come from `timeline` for the page asked.
async fn answering(timeline: impl Fn(u32) -> Reply + Send + Sync + 'static) -> Server {
    Server::start(move |req| {
        let path = req.path();
        if path.ends_with("/timeline") {
            let page = req.param("page").and_then(|p| p.parse().ok()).unwrap_or(1);
            return timeline(page);
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base_of(req), 5))
    })
    .await
}

fn summarized(detail: &IssueDetail) -> Vec<(IssueActivityKind, String, Option<String>)> {
    detail
        .activity
        .iter()
        .map(|one| {
            (
                one.kind,
                one.at.clone(),
                one.actor.as_ref().map(|a| a.login.clone()),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_close_and_a_reopen_are_the_activity_oldest_first_and_nothing_else() {
    let server = answering(|page| {
        if page > 1 {
            return Reply::json(&json!([]));
        }
        Reply::json(&json!([
            entry("comment", "2026-11-01T12:00:00Z", Some("ann")),
            entry("close", "2026-11-02T00:00:00Z", Some("ann")),
            entry("label", "2026-11-02T06:00:00Z", Some("ann")),
            entry("reopen", "2026-11-03T00:00:00Z", None),
            entry("commit_ref", "2026-11-03T06:00:00Z", Some("bo")),
            entry("close", "2026-11-04T00:00:00Z", Some("bo")),
            entry("close", "", Some("bo")),
        ]))
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(
        summarized(&detail),
        vec![
            (
                IssueActivityKind::Closed,
                "2026-11-02T00:00:00Z".to_owned(),
                Some("ann".to_owned())
            ),
            (
                IssueActivityKind::Reopened,
                "2026-11-03T00:00:00Z".to_owned(),
                None
            ),
            (
                IssueActivityKind::Closed,
                "2026-11-04T00:00:00Z".to_owned(),
                Some("bo".to_owned())
            ),
        ]
    );
    // Forgejo keeps no reason for a close, so none is invented.
    assert!(detail.activity.iter().all(|one| one.close_reason.is_none()));
}

#[tokio::test]
async fn the_timeline_is_read_at_forgejos_page_size() {
    let server = answering(|_| Reply::json(&json!([]))).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert!(detail.activity.is_empty());
    let asked = server
        .seen()
        .into_iter()
        .find(|req| req.path().ends_with("/issues/5/timeline"))
        .expect("the timeline was read");
    assert_eq!(asked.param("limit").as_deref(), Some("50"));
    assert_eq!(asked.param("page").as_deref(), Some("1"));
}

#[tokio::test]
async fn more_than_fifty_events_keep_the_newest_fifty_oldest_first() {
    // 60 events over two pages: the first page is full, the second is short.
    let server = answering(|page| {
        let rows: Vec<Value> = (0..60)
            .map(|n| {
                entry(
                    if n % 2 == 0 { "close" } else { "reopen" },
                    &format!("2026-11-01T00:{n:02}:00Z"),
                    Some("ann"),
                )
            })
            .collect();
        let start = (page as usize - 1) * 50;
        let end = (start + 50).min(rows.len());
        Reply::json(&Value::Array(rows[start.min(end)..end].to_vec()))
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[0].at, "2026-11-01T00:10:00Z");
    assert_eq!(detail.activity[49].at, "2026-11-01T00:59:00Z");
}

#[tokio::test]
async fn a_timeline_past_the_pages_read_is_unknown_not_shown_without_its_end() {
    let server = answering(|_| {
        Reply::json(&Value::Array(
            (0..50)
                .map(|n| entry("close", &format!("2026-11-01T00:{n:02}:00Z"), Some("ann")))
                .collect(),
        ))
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.summary.key, "5");
    assert!(detail.activity.is_empty());
}

#[tokio::test]
async fn a_timeline_forgejo_will_not_answer_leaves_the_issue_shown_with_no_event() {
    for reply in [
        (403, b"{}".to_vec()),
        (404, b"{}".to_vec()),
        (200, b"not json".to_vec()),
        (200, br#"{"message":"an object, not a list"}"#.to_vec()),
    ] {
        let server = answering(move |_| Reply::raw(reply.0, reply.1.clone())).await;
        let detail = reader(&server).get("grp/proj", "5").await.unwrap();
        assert_eq!(detail.summary.key, "5");
        assert!(detail.activity.is_empty());
    }
}

/// A server holding `entries` timeline entries that pages them at `cap` whatever limit is asked for, and says how many
/// there are in `X-Total-Count` when `with_total` is set. Entry `n` is a close at minute `n`, or a comment when `quiet(n)`.
async fn paging(
    entries: usize,
    cap: usize,
    with_total: bool,
    quiet: impl Fn(usize) -> bool + Send + Sync + 'static,
) -> Server {
    answering(move |page| {
        let rows: Vec<Value> = (0..entries)
            .map(|n| {
                let kind = if quiet(n) {
                    "comment"
                } else if n % 2 == 0 {
                    "close"
                } else {
                    "reopen"
                };
                entry(
                    kind,
                    &format!("2026-11-01T{:02}:{:02}:00Z", n / 60, n % 60),
                    Some("ann"),
                )
            })
            .collect();
        let start = ((page as usize).max(1) - 1) * cap;
        let end = (start + cap).min(rows.len());
        let reply = Reply::json(&Value::Array(rows[start.min(end)..end].to_vec()));
        if with_total {
            reply.header("x-total-count", &entries.to_string())
        } else {
            reply
        }
    })
    .await
}

#[tokio::test]
async fn a_250_entry_timeline_is_read_from_its_end_by_the_total() {
    let server = paging(250, 50, true, |_| false).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[0].at, "2026-11-01T03:20:00Z");
    assert_eq!(detail.activity[49].at, "2026-11-01T04:09:00Z");
    // The first page (for the total), then the last page; nothing in between is read.
    let pages: Vec<_> = server
        .seen()
        .iter()
        .filter(|req| req.path().ends_with("/timeline"))
        .filter_map(|req| req.param("page"))
        .collect();
    assert_eq!(pages, vec!["1", "5"]);
}

#[tokio::test]
async fn a_server_that_pages_below_fifty_still_gives_the_newest_events() {
    // An admin capped a page at 25: a short page is not the end, and the total says how long the timeline is.
    let server = paging(60, 25, true, |_| false).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[0].at, "2026-11-01T00:10:00Z");
    assert_eq!(detail.activity[49].at, "2026-11-01T00:59:00Z");
}

#[tokio::test]
async fn a_server_cap_below_fifty_is_not_read_as_the_end_without_a_total() {
    let server = paging(60, 25, false, |_| false).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[49].at, "2026-11-01T00:59:00Z");
}

#[tokio::test]
async fn the_newest_events_are_found_among_comments_from_the_end() {
    // 250 entries, only the last three are state changes: the end of the timeline holds them.
    let server = paging(250, 50, true, |n| n < 247).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 3);
    assert_eq!(detail.activity[0].at, "2026-11-01T04:07:00Z");
}

#[tokio::test]
async fn a_total_equal_to_the_page_length_is_not_trusted() {
    // Some releases set X-Total-Count to the length of the page returned: 60 entries at 25 a page.
    let server = answering(|page| {
        let start = (page as usize - 1) * 25;
        let rows: Vec<Value> = (start..60.min(start + 25))
            .map(|n| {
                let kind = if n % 2 == 0 { "close" } else { "reopen" };
                entry(
                    kind,
                    &format!("2026-11-01T{:02}:{:02}:00Z", n / 60, n % 60),
                    Some("ann"),
                )
            })
            .collect();
        let count = rows.len().to_string();
        Reply::json(&Value::Array(rows)).header("x-total-count", &count)
    })
    .await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[49].at, "2026-11-01T00:59:00Z");
}

#[tokio::test]
async fn a_page_budget_that_stops_short_of_the_start_is_unknown_not_a_partial_tail() {
    // 72 entries at 12 a page is 6 pages; four pages from the end hold 48 events, fewer than 50 with more before them.
    let server = paging(72, 12, true, |_| false).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert!(detail.activity.is_empty());
}

#[tokio::test]
async fn an_empty_first_page_with_a_total_is_no_activity_not_a_panic() {
    let server = answering(|_| Reply::json(&json!([])).header("x-total-count", "1")).await;
    let detail = reader(&server).get("grp/proj", "5").await.unwrap();
    assert!(detail.activity.is_empty());
}
