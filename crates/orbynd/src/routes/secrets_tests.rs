//! Settings › Secrets routes: the remote refusal on every write, the credential, and that the route table and the core's
//! change marker (`redaction::changes`) agree, so an agent holding the token is refused whichever route it names.

use std::collections::BTreeSet;

use orbyn_core::redaction::changes::{READS, STATE_CHANGING, changes_redaction_state};
use serde_json::json;

use super::fixture::{self, Served};

fn serve(name: &str, remote: bool) -> Served {
    fixture::serve(&format!("orbynd-secrets-{name}"), remote)
}

fn ours(app: &Served) -> Vec<(String, String)> {
    app.routes
        .iter()
        .filter(|(_, path)| path.starts_with("/api/settings/secrets"))
        .cloned()
        .collect()
}

fn concrete(path: &str) -> String {
    path.replace("{id}", "x")
}

/// The write list is local-only. Of the reads, the saved pattern's text is local-only too, while the list and a
/// pattern test stay open to a remote viewer: the loop pins each read's real answer instead of expecting every
/// `READS` entry to be refused.
#[tokio::test]
async fn a_remote_viewer_cannot_change_or_read_a_pattern_s_text() {
    let app = serve("remote", true);
    for (method, path) in STATE_CHANGING {
        let (status, body) = app
            .call_as(
                method,
                &concrete(path),
                Some(json!({})),
                Some("token"),
                None,
            )
            .await;
        assert_eq!(
            (status, body["code"].as_str()),
            (403, Some("local_only")),
            "{method} {path}"
        );
    }
    for (method, path) in READS {
        let body = if *path == "/api/settings/secrets/patterns/test" {
            json!({
                "pattern": "secret",
                "kind": "text",
                "applies_to": "anywhere",
                "sample": "a secret value",
            })
        } else {
            json!({})
        };
        let (status, reply) = app
            .call_as(method, &concrete(path), Some(body), Some("token"), None)
            .await;
        match (*method, *path) {
            ("GET", "/api/settings/secrets/patterns/{id}") => assert_eq!(
                (status, reply["code"].as_str()),
                (403, Some("local_only")),
                "{method} {path}"
            ),
            ("GET", "/api/settings/secrets")
            | ("GET", "/api/settings/secrets/ledger")
            | ("POST", "/api/settings/secrets/patterns/test") => {
                assert_eq!(status, 200, "{method} {path}")
            }
            _ => panic!("a READS entry has no expected remote answer: {method} {path}"),
        }
    }
}

#[tokio::test]
async fn every_route_needs_the_credential() {
    let app = serve("token", false);
    for (method, path) in ours(&app) {
        let (status, _) = app
            .call_as(&method, &concrete(&path), Some(json!({})), None, None)
            .await;
        assert_eq!(status, 401, "{method} {path}");
    }
}

#[tokio::test]
async fn the_routes_and_the_core_marker_list_the_same_routes() {
    let app = serve("table", false);
    let served: BTreeSet<String> = ours(&app).iter().map(|(m, p)| format!("{m} {p}")).collect();
    let listed: BTreeSet<String> = STATE_CHANGING
        .iter()
        .chain(READS)
        .map(|(m, p)| format!("{m} {p}"))
        .collect();
    assert_eq!(
        served, listed,
        "a route under /api/settings/secrets is in neither list or in both"
    );
    for (_, path) in STATE_CHANGING {
        assert!(changes_redaction_state(&concrete(path)), "{path}");
    }
}

#[tokio::test]
async fn ledger_route_returns_redacted_entries_and_rejects_bad_queries() {
    let app = serve("ledger", false);
    app.core
        .change_redaction_format("local", "jwt", false)
        .unwrap();

    let (status, body) = app.get("/api/settings/secrets/ledger").await;
    assert_eq!(status, 200);
    assert_eq!(body["crew_locked"], true);
    assert_eq!(body["total"], 1);
    assert_eq!(body["entries"][0]["source"], "settings");
    assert_eq!(body["entries"][0]["category"], "redaction.format");

    let (status, filtered_body) = app
        .get("/api/settings/secrets/ledger?thread_id=thread-none&limit=10&offset=0")
        .await;
    assert_eq!(status, 200);
    assert_eq!(filtered_body["total"], 0);
    assert!(filtered_body["entries"].as_array().unwrap().is_empty());

    let (status, _) = app.get("/api/settings/secrets/ledger?limit=0").await;
    assert_eq!(status, 400);
}
