//! The Linear issue activity: the close and reopen events of an issue's `history`, read beside the detail against a
//! local fake server (docs/issues.md).

use super::tests::{detail_reply, query_of, reader, row, variables_of};
use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;

fn change(at: &str, from: Option<&str>, to: Option<&str>, who: Option<&str>) -> Value {
    json!({
        "createdAt": at,
        "fromState": from.map(|kind| json!({ "type": kind })),
        "toState": to.map(|kind| json!({ "type": kind })),
        "actor": who.map(|name| json!({ "name": name, "displayName": "Shown" })),
    })
}

fn history(rows: Vec<Value>) -> Reply {
    Reply::json(&json!({ "data": { "issue": { "history": {
        "nodes": rows, "pageInfo": { "hasNextPage": false, "endCursor": null }
    } } } }))
}

/// A server that answers the detail read with the issue and the history read with `reply`.
async fn answering(reply: impl Fn() -> Reply + Send + Sync + 'static) -> Server {
    Server::start(move |req| {
        if query_of(req).contains("query OrbynIssueHistory(") {
            reply()
        } else {
            detail_reply(row("ENG-5"), Vec::new())
        }
    })
    .await
}

#[tokio::test]
async fn a_close_and_a_reopen_are_the_activity_oldest_first() {
    // Linear's rows come in no promised order, so the detail sorts them by date.
    let server = answering(|| {
        history(vec![
            change(
                "2026-11-04T00:00:00Z",
                Some("started"),
                Some("canceled"),
                Some("bo"),
            ),
            change(
                "2026-11-03T12:00:00Z",
                Some("started"),
                Some("started"),
                None,
            ),
            change(
                "2026-11-03T00:00:00Z",
                Some("completed"),
                Some("started"),
                None,
            ),
            change(
                "2026-11-02T00:00:00Z",
                Some("started"),
                Some("completed"),
                Some("ann"),
            ),
        ])
    })
    .await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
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
                Some("Shown")
            ),
            (IssueActivityKind::Reopened, "2026-11-03T00:00:00Z", None),
            (
                IssueActivityKind::Closed,
                "2026-11-04T00:00:00Z",
                Some("Shown")
            ),
        ]
    );
    // Linear keeps no close reason apart from the state type, so none is invented.
    assert!(detail.activity.iter().all(|one| one.close_reason.is_none()));
    let asked = server
        .seen()
        .into_iter()
        .find(|req| query_of(req).contains("query OrbynIssueHistory("))
        .expect("the history was read");
    assert_eq!(variables_of(&asked)["id"], "ENG-5");
}

#[tokio::test]
async fn only_a_move_across_the_closed_line_is_shown() {
    let server = answering(|| {
        history(vec![
            // closed to closed, open to open, no new state, no date, and a duplicate close.
            change(
                "2026-11-01T00:00:00Z",
                Some("completed"),
                Some("canceled"),
                None,
            ),
            change(
                "2026-11-01T01:00:00Z",
                Some("backlog"),
                Some("started"),
                None,
            ),
            change("2026-11-01T02:00:00Z", Some("started"), None, None),
            change("", Some("started"), Some("completed"), None),
            change(
                "2026-11-01T03:00:00Z",
                Some("started"),
                Some("duplicate"),
                None,
            ),
            // The previous state is unavailable: not known to be open, so not a close.
            change("2026-11-01T04:00:00Z", None, Some("canceled"), None),
        ])
    })
    .await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
    assert_eq!(detail.activity.len(), 1);
    assert_eq!(detail.activity[0].kind, IssueActivityKind::Closed);
    assert_eq!(detail.activity[0].at, "2026-11-01T03:00:00Z");
}

#[tokio::test]
async fn at_most_fifty_events_are_kept_oldest_first() {
    let server = answering(|| {
        history(
            (0..60)
                .map(|n| {
                    let (from, to) = if n % 2 == 0 {
                        ("started", "completed")
                    } else {
                        ("completed", "started")
                    };
                    change(
                        &format!("2026-11-01T00:{n:02}:00Z"),
                        Some(from),
                        Some(to),
                        None,
                    )
                })
                .collect(),
        )
    })
    .await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    // The newest 50 stay, oldest first.
    assert_eq!(detail.activity[0].at, "2026-11-01T00:10:00Z");
    assert_eq!(detail.activity[49].at, "2026-11-01T00:59:00Z");
}

#[tokio::test]
async fn a_history_linear_will_not_answer_leaves_the_issue_shown_with_no_event() {
    for reply in [
        (|| Reply::status(500)) as fn() -> Reply,
        || Reply::json(&json!({ "errors": [{ "message": "nope" }] })),
        || Reply::json(&json!({ "data": { "issue": { "history": "wrong" } } })),
        || Reply::json(&json!({ "data": { "issue": null } })),
        || Reply::raw(200, b"not json".to_vec()),
    ] {
        let server = answering(reply).await;
        let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
        assert_eq!(detail.summary.key, "ENG-5");
        assert!(detail.activity.is_empty());
    }
}

/// A server that pages the history as `rows` (newest first, as Linear is assumed to send it) 50 at a time.
async fn paged(rows: Vec<Value>, endless: bool) -> Server {
    Server::start(move |req| {
        if !query_of(req).contains("query OrbynIssueHistory(") {
            return detail_reply(row("ENG-5"), Vec::new());
        }
        let start: usize = variables_of(req)["after"]
            .as_str()
            .and_then(|cursor| cursor.parse().ok())
            .unwrap_or(0);
        let end = (start + 50).min(rows.len());
        let more = endless || end < rows.len();
        let nodes: Vec<Value> = rows.get(start..end).unwrap_or_default().to_vec();
        Reply::json(&json!({ "data": { "issue": { "history": {
            "nodes": nodes, "pageInfo": { "hasNextPage": more, "endCursor": (if endless { start + 50 } else { end }).to_string() }
        } } } }))
    })
    .await
}

fn long_history(count: usize) -> Vec<Value> {
    // Newest first; the newest change is the close, the rest are noise that is not a state change.
    let mut rows = vec![change(
        "2026-12-01T00:00:00Z",
        Some("started"),
        Some("completed"),
        Some("ann"),
    )];
    rows.extend((1..count).map(|n| {
        change(
            &format!("2026-11-{:02}T{:02}:00:00Z", 1 + n / 24, n % 24),
            Some("started"),
            Some("started"),
            None,
        )
    }));
    rows
}

#[tokio::test]
async fn a_long_history_is_followed_page_by_page_so_the_newest_close_is_found() {
    let server = paged(long_history(120), false).await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
    assert_eq!(detail.activity.len(), 1);
    assert_eq!(detail.activity[0].kind, IssueActivityKind::Closed);
    assert_eq!(detail.activity[0].at, "2026-12-01T00:00:00Z");
    let reads = server
        .seen()
        .iter()
        .filter(|req| query_of(req).contains("query OrbynIssueHistory("))
        .count();
    assert_eq!(reads, 3);
}

#[tokio::test]
async fn a_history_longer_than_the_bound_leaves_the_activity_unknown() {
    let server = paged(long_history(120), true).await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
    assert!(detail.activity.is_empty());
    let reads = server
        .seen()
        .iter()
        .filter(|req| query_of(req).contains("query OrbynIssueHistory("))
        .count();
    assert_eq!(reads, 5);
}

#[tokio::test]
async fn a_close_whose_previous_state_is_unavailable_is_not_shown() {
    let server = answering(|| {
        history(vec![
            change("2026-11-01T00:00:00Z", None, Some("canceled"), None),
            change("2026-11-02T00:00:00Z", None, Some("started"), None),
        ])
    })
    .await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
    assert!(detail.activity.is_empty());
}

#[tokio::test]
async fn a_cursor_that_does_not_advance_leaves_the_activity_unknown() {
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = reads.clone();
    let server = Server::start(move |req| {
        if !query_of(req).contains("query OrbynIssueHistory(") {
            return detail_reply(row("ENG-5"), Vec::new());
        }
        // The second page repeats the cursor it was asked with; a third read would end the history.
        let n = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let node = change(
            "2026-11-02T00:00:00Z",
            Some("started"),
            Some("completed"),
            None,
        );
        Reply::json(&json!({ "data": { "issue": { "history": {
            "nodes": [node],
            "pageInfo": { "hasNextPage": n < 2, "endCursor": "c1" }
        } } } }))
    })
    .await;
    let detail = reader(&server).get("ENG", "ENG-5").await.unwrap();
    assert!(detail.activity.is_empty());
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
}
