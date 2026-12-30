//! The web issues client against the service's contract (docs/issues.md): every request the client sends.
//!
//! `tests/fixtures/issues_web_requests.json` is written by the web test `httpRequests.contract.test.ts`, which drives each client
//! call and requires it to emit exactly that request. This test takes the same entries and requires, with no network and no
//! tracker, that for each one
//! - the route is one the service serves (`tests/routes.json`, generated from the router) under that method;
//! - the JSON body reads into the service's own contract type and writes back out with every field the web sent, so a field the
//!   service renamed, dropped or never read is a failure here, not a silently ignored value;
//! - the query is one the route accepts: a list query parses with `IssueQuery::from_pairs`, and every other read carries exactly
//!   the names its extractor reads.
//!
//! To change a request on purpose, regenerate the fixture from the web (see that test) and read the diff.

use std::collections::BTreeSet;
use std::path::PathBuf;

use orbyn_contracts::{
    CommentIssue, ConnectTracker, CreateIssue, DismissIssueMatch, IssueKey, IssueSetStateInput,
    IssueUpdateInput, ReactIssue, SetProjectIssueTracker, StartIssueThread, TrackerKind,
};
use orbyn_core::issues::IssueQuery;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

fn tests_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn read(path: PathBuf) -> Value {
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not JSON: {error}", path.display()))
}

/// The body read into `T` and written back: every non-null field the web sent must survive.
fn survives<T: DeserializeOwned + Serialize>(name: &str, body: &Value) {
    let read: T = serde_json::from_value(body.clone())
        .unwrap_or_else(|error| panic!("{name}: the service cannot read the web's body: {error}"));
    let written = serde_json::to_value(read).unwrap();
    for (field, sent) in body.as_object().expect("a JSON object body") {
        if sent.is_null() {
            continue;
        }
        assert_eq!(
            written.get(field),
            Some(sent),
            "{name}: the service drops or changes `{field}`, which the web sends"
        );
    }
}

fn pairs(entry: &Value) -> Vec<(String, String)> {
    entry["query"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            (
                pair[0].as_str().unwrap().to_owned(),
                pair[1].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn names(pairs: &[(String, String)]) -> BTreeSet<&str> {
    pairs.iter().map(|(name, _)| name.as_str()).collect()
}

fn tracker(text: &str) -> TrackerKind {
    serde_json::from_value(Value::String(text.to_owned()))
        .unwrap_or_else(|_| panic!("`{text}` is not a tracker the service knows"))
}

#[test]
fn every_request_the_web_sends_is_one_the_service_reads() {
    let table = read(tests_dir().join("routes.json"));
    let served: BTreeSet<(String, String)> = table["protected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row[0].as_str().unwrap().to_owned(),
                row[1].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let fixture = read(tests_dir().join("fixtures/issues_web_requests.json"));
    let entries = fixture.as_array().expect("the fixture is a list");
    assert!(entries.len() >= 30, "the fixture lost entries");

    let mut routes = BTreeSet::new();
    for entry in entries {
        let name = entry["name"].as_str().unwrap();
        let route = entry["route"].as_str().unwrap();
        let (method, pattern) = route.split_once(' ').unwrap();
        assert_eq!(method, entry["method"].as_str().unwrap(), "{name}");
        assert!(
            served.contains(&(method.to_owned(), pattern.to_owned())),
            "{name}: the service serves no {route}"
        );
        routes.insert(route.to_owned());
        let query = pairs(entry);
        let body = &entry["body"];

        match route {
            "GET /api/issues" => {
                let parsed = IssueQuery::from_pairs(&query).unwrap_or_else(|error| {
                    panic!("{name}: the service refuses the list query: {error}")
                });
                if name == "list, every filter and a page" {
                    assert_eq!(parsed.tracker, Some(TrackerKind::Linear));
                    assert_eq!(parsed.labels, ["bug", "good first"]);
                    assert_eq!(parsed.text, "icon picker");
                    assert_eq!(parsed.cursors.len(), 2);
                    assert_eq!(format!("{:?}", parsed.sort), "Created");
                    assert_eq!(format!("{:?}", parsed.assignee), "Me");
                    assert_eq!(format!("{:?}", parsed.state), "Closed");
                }
            }
            "GET /api/issues/item" | "GET /api/issues/draft" | "GET /api/issues/matches" => {
                assert_eq!(
                    names(&query),
                    BTreeSet::from(["tracker", "scope", "key"]),
                    "{name}"
                );
                let object: Map<String, Value> = query
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                serde_json::from_value::<IssueKey>(Value::Object(object))
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            "GET /api/issues/templates" => {
                assert_eq!(
                    names(&query),
                    BTreeSet::from(["tracker", "scope"]),
                    "{name}"
                );
                let (_, value) = query.iter().find(|(k, _)| k == "tracker").unwrap();
                tracker(value);
            }
            "GET /api/issues/candidates" => {
                // The not-offered probe sends neither name; a real read sends both.
                let given = names(&query);
                assert!(
                    given.is_empty() || given == BTreeSet::from(["tracker", "scope"]),
                    "{name}: {given:?}"
                );
                if let Some((_, value)) = query.iter().find(|(k, _)| k == "tracker") {
                    tracker(value);
                }
            }
            "GET /api/issues/find" => {
                assert!(names(&query).contains("q"), "{name}: find needs q");
                assert!(
                    names(&query).is_subset(&BTreeSet::from(["q", "detail"])),
                    "{name}"
                );
                if let Some((_, detail)) = query.iter().find(|(k, _)| k == "detail") {
                    assert!(matches!(detail.as_str(), "1" | "true"), "{name}");
                }
            }
            "GET /api/issues/trackers/{tracker}/scopes" => {
                assert!(
                    names(&query).is_subset(&BTreeSet::from(["search"])),
                    "{name}"
                );
                tracker(entry["path"].as_str().unwrap().split('/').nth(4).unwrap());
            }
            "GET /api/issues/trackers"
            | "GET /api/issues/links"
            | "GET /api/projects/{id}/issue-tracker" => {
                assert!(query.is_empty(), "{name}: the route reads no query");
            }
            "POST /api/issues/trackers/{tracker}/connect" => {
                tracker(entry["path"].as_str().unwrap().split('/').nth(4).unwrap());
                survives::<ConnectTracker>(name, body);
            }
            "POST /api/issues/trackers/{tracker}/disconnect" => {
                tracker(entry["path"].as_str().unwrap().split('/').nth(4).unwrap());
                assert!(body.is_null(), "{name}: the route reads no body");
            }
            "POST /api/projects/{id}/issue-tracker" => {
                survives::<SetProjectIssueTracker>(name, body)
            }
            "POST /api/threads/{id}/issue-links" | "POST /api/threads/{id}/issue-links/remove" => {
                survives::<IssueKey>(name, body);
                assert_eq!(
                    body.as_object().unwrap().len(),
                    3,
                    "{name}: a link names the issue and nothing else"
                );
            }
            "POST /api/issues/start-thread" => survives::<StartIssueThread>(name, body),
            "POST /api/issues/item/create" => survives::<CreateIssue>(name, body),
            "POST /api/issues/item/update" => survives::<IssueUpdateInput>(name, body),
            "POST /api/issues/item/state" => survives::<IssueSetStateInput>(name, body),
            "POST /api/issues/item/comment" => survives::<CommentIssue>(name, body),
            "POST /api/issues/item/react" => survives::<ReactIssue>(name, body),
            "POST /api/issues/matches/dismiss" | "POST /api/issues/matches/undismiss" => {
                survives::<DismissIssueMatch>(name, body)
            }
            other => panic!("{name}: no check for {other}; add one here"),
        }
        if method == "GET" {
            assert!(body.is_null(), "{name}: a read sends no body");
        }
    }

    // Every issues route the client calls is in the fixture: a route added to the client without a case here is not pinned.
    for expected in [
        "GET /api/issues/trackers",
        "GET /api/issues/trackers/{tracker}/scopes",
        "POST /api/issues/trackers/{tracker}/connect",
        "POST /api/issues/trackers/{tracker}/disconnect",
        "GET /api/projects/{id}/issue-tracker",
        "POST /api/projects/{id}/issue-tracker",
        "GET /api/issues",
        "GET /api/issues/item",
        "GET /api/issues/links",
        "GET /api/issues/find",
        "GET /api/issues/matches",
        "GET /api/issues/draft",
        "GET /api/issues/templates",
        "GET /api/issues/candidates",
        "POST /api/issues/item/create",
        "POST /api/issues/item/update",
        "POST /api/issues/item/state",
        "POST /api/issues/item/comment",
        "POST /api/issues/item/react",
        "POST /api/issues/matches/dismiss",
        "POST /api/issues/matches/undismiss",
        "POST /api/issues/start-thread",
        "POST /api/threads/{id}/issue-links",
        "POST /api/threads/{id}/issue-links/remove",
    ] {
        assert!(
            routes.contains(expected),
            "the fixture has no request for {expected}"
        );
    }
}
