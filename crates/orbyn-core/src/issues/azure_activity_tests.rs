//! The Azure DevOps issue activity: the close and reopen events derived from a work item's revisions, read beside
//! the detail against a local fake server (docs/issues.md).

use super::tests::{base_of, item, reader};
use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;

fn revision(state: &str, at: &str, by: Option<&str>) -> Value {
    let mut fields = json!({ "System.State": state, "System.ChangedDate": at });
    if let Some(login) = by {
        fields["System.ChangedBy"] = json!({ "uniqueName": login });
    }
    json!({ "id": 1, "rev": 1, "fields": fields })
}

async fn answering(revisions: Reply) -> Server {
    let revisions = std::sync::Arc::new(std::sync::Mutex::new(Some(revisions)));
    Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/revisions") {
            return revisions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
                .unwrap_or_else(|| Reply::json(&json!({ "count": 0, "value": [] })));
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!({ "count": 0, "comments": [] }));
        }
        if path.ends_with("/states") {
            return Reply::json(&json!({ "count": 3, "value": [
                { "name": "Active", "category": "InProgress" },
                { "name": "Shipped", "category": "Completed" },
                { "name": "Closed", "category": "Completed" },
            ] }));
        }
        Reply::json(&item(&base, 7, "Closed"))
    })
    .await
}

fn list(revisions: &[Value]) -> Reply {
    Reply::json(&json!({ "count": revisions.len(), "value": revisions }))
}

#[tokio::test]
async fn a_close_and_a_reopen_are_the_activity_oldest_first() {
    let server = answering(list(&[
        revision("New", "2026-11-01T00:00:00Z", Some("ann@example.test")),
        revision("Active", "2026-11-01T06:00:00Z", Some("ann@example.test")),
        revision("Closed", "2026-11-02T00:00:00Z", Some("ann@example.test")),
        revision("Active", "2026-11-03T00:00:00Z", None),
        // A change inside closed states and a change that keeps the state are not events.
        revision("Done", "2026-11-04T00:00:00Z", Some("bo@example.test")),
        revision("Removed", "2026-11-05T00:00:00Z", Some("bo@example.test")),
    ]))
    .await;
    let detail = reader(&server).get("org/proj", "7").await.unwrap();
    let got: Vec<_> = detail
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
        got,
        vec![
            (
                IssueActivityKind::Closed,
                "2026-11-02T00:00:00Z",
                Some("ann@example.test")
            ),
            (IssueActivityKind::Reopened, "2026-11-03T00:00:00Z", None),
            (
                IssueActivityKind::Closed,
                "2026-11-04T00:00:00Z",
                Some("bo@example.test")
            ),
        ]
    );
    assert!(detail.activity.iter().all(|one| one.close_reason.is_none()));
}

#[tokio::test]
async fn a_custom_closed_state_is_closed_by_its_category() {
    let server = answering(list(&[
        revision("Active", "2026-11-01T00:00:00Z", Some("ann@example.test")),
        revision("Shipped", "2026-11-02T00:00:00Z", Some("ann@example.test")),
    ]))
    .await;
    let detail = reader(&server).get("org/proj", "7").await.unwrap();
    assert_eq!(detail.activity.len(), 1);
    assert_eq!(detail.activity[0].kind, IssueActivityKind::Closed);
}

/// A fake that pages like Azure DevOps: ascending order, `$top` and `$skip` honoured.
async fn paged(revisions: Vec<Value>) -> Server {
    paged_at(revisions, usize::MAX).await
}

/// The same, with a page capped at `cap` whatever `$top` asks for.
async fn paged_at(revisions: Vec<Value>, cap: usize) -> Server {
    Server::start(move |req| {
        let base = base_of(req);
        let path = req.path();
        if path.ends_with("/revisions") {
            let top: usize = req
                .param("$top")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
                .min(cap);
            let skip: usize = req.param("$skip").and_then(|v| v.parse().ok()).unwrap_or(0);
            let page: Vec<_> = revisions.iter().skip(skip).take(top).cloned().collect();
            return list(&page);
        }
        if path.ends_with("/comments") {
            return Reply::json(&json!({ "count": 0, "comments": [] }));
        }
        if path.ends_with("/states") {
            return Reply::json(&json!({ "count": 0, "value": [] }));
        }
        Reply::json(&item(&base, 7, "Closed"))
    })
    .await
}

fn stamp(i: usize) -> String {
    format!("2026-02-01T{:02}:{:02}:00Z", i / 60 % 24, i % 60)
}

#[tokio::test]
async fn a_long_history_is_paged_and_the_newest_fifty_events_are_kept_oldest_first() {
    // 451 revisions: the first opens, then closes and reopens alternate, so the close is in the last page.
    let mut revisions = vec![revision("Active", "2026-01-01T00:00:00Z", None)];
    for i in 0..450usize {
        let state = if i.is_multiple_of(2) {
            "Closed"
        } else {
            "Active"
        };
        revisions.push(revision(state, &stamp(i), None));
    }
    let server = paged(revisions).await;
    let detail = reader(&server).get("org/proj", "7").await.unwrap();
    assert_eq!(detail.activity.len(), 50);
    assert_eq!(detail.activity[0].at, stamp(400));
    assert_eq!(detail.activity[49].at, stamp(449));
    assert_eq!(detail.activity[48].kind, IssueActivityKind::Closed);
    let skips: Vec<_> = server
        .seen()
        .into_iter()
        .filter(|req| req.path().ends_with("/revisions"))
        .filter_map(|req| req.param("$skip"))
        .collect();
    // Only an empty page is the end; `$skip` is what was received, so the last read starts at 451.
    assert_eq!(skips, ["0", "200", "400", "451"]);
}

#[tokio::test]
async fn a_history_past_the_page_bound_is_unknown_not_cut() {
    let revisions: Vec<_> = (0..2100usize)
        .map(|i| {
            revision(
                if i.is_multiple_of(2) {
                    "Active"
                } else {
                    "Closed"
                },
                &stamp(i),
                None,
            )
        })
        .collect();
    let server = paged(revisions).await;
    let detail = reader(&server).get("org/proj", "7").await.unwrap();
    assert!(detail.activity.is_empty());
}

#[tokio::test]
async fn revisions_azure_devops_will_not_answer_leave_the_item_shown_with_no_event() {
    for reply in [
        Reply::raw(403, b"{}".to_vec()),
        Reply::raw(404, b"{}".to_vec()),
        Reply::raw(200, b"not json".to_vec()),
        Reply::json(&json!({ "value": "not a list" })),
        Reply::json(&json!([])),
    ] {
        let server = answering(reply).await;
        let detail = reader(&server).get("org/proj", "7").await.unwrap();
        assert_eq!(detail.summary.key, "7");
        assert!(detail.activity.is_empty());
    }
}

#[tokio::test]
async fn a_server_that_caps_a_page_below_top_still_gives_the_whole_history() {
    // 150 revisions at 100 a page: the close is in the second page, which `$skip` must reach by what was received.
    let mut revisions = vec![revision("Active", "2026-01-01T00:00:00Z", None)];
    revisions.extend((0..148).map(|i| revision("Active", &stamp(i), None)));
    revisions.push(revision("Closed", &stamp(149), None));
    let server = paged_at(revisions, 100).await;
    let detail = reader(&server).get("org/proj", "7").await.unwrap();
    assert_eq!(detail.activity.len(), 1);
    assert_eq!(detail.activity[0].kind, IssueActivityKind::Closed);
}
