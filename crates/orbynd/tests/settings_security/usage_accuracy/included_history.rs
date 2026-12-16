//! Included-history counter and coverage note (U6 follow-up).

use super::*;

/// A request marked as included in local history counts once while the scan covers its day,
/// and is counted with a coverage note when the scan has no entry for that day.
#[tokio::test]
async fn included_history_requests_count_once_only_when_the_scan_covers_their_day() {
    let dir = TempDir::new();
    let claude = dir.path().join("claude-home");
    std::fs::create_dir_all(claude.join("projects/p")).unwrap();
    std::fs::write(
        claude.join("projects/p/s.jsonl"),
        r#"{"timestamp":"2026-12-09T10:00:00Z","message":{"id":"old-1","model":"claude-sonnet-4-5","usage":{"input_tokens":400,"cache_read_input_tokens":600,"output_tokens":200}}}"#,
    )
    .unwrap();
    let service = support::Service::start(&dir.path().join("data"), isolated_env(&dir));
    let store = Store::open(&dir.path().join("data/orbyn.sqlite3"), "fixture").unwrap();

    // The scan covers 2026-12-09, so this stored request is the same call as its history.
    let mut covered = identity("claude", "claude", "covered", "2026-12-09T12:00:00Z");
    covered.overlap = Some("included_in_history".into());
    assert!(record(
        &store,
        &covered,
        Provider::Anthropic,
        &json!({
            "input_tokens": 500,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));
    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(
        engine_tokens(&engine),
        1200,
        "history counts the call once, not history + stored request: {engine}"
    );
    let contributions = engine["contributions"].as_array().unwrap();
    assert_eq!(contributions.len(), 1, "{engine}");
    assert_eq!(contributions[0]["relation"], "included_in_history");
    assert_eq!(contributions[0]["tokens"], 500);
    assert!(
        engine["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note
                .as_str()
                .unwrap()
                .contains("already counted by local history")),
        "the contribution is labelled: {engine}"
    );
    let page = service.json("/api/usage/requests").await;
    let rows = page["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["harness"], "claude");
    assert_eq!(rows[0]["overlap"], "included_in_history");
    assert_eq!(rows[0]["billable"], false);

    // The scan has no entry for 2026-12-10: that stored request is counted, and labelled.
    let mut uncovered = identity("claude", "claude", "uncovered", "2026-12-10T12:00:00Z");
    uncovered.overlap = Some("included_in_history".into());
    assert!(record(
        &store,
        &uncovered,
        Provider::Anthropic,
        &json!({
            "input_tokens": 700,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));
    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(engine_tokens(&engine), 1900, "{engine}");
    assert_eq!(engine["contributions"].as_array().unwrap().len(), 1);
    assert!(
        engine["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note
                .as_str()
                .unwrap()
                .contains("Stored request usage on 2026-12-10 is counted because the local history scan has no entry")),
        "the uncovered history day is labelled: {engine}"
    );
    let account = engine["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["account"] == "claude")
        .expect("the stored requests and history share the default account");
    assert_eq!(account["tokens"], 1900);
    let page = service.json("/api/usage/requests").await;
    assert_eq!(page["requests"].as_array().unwrap().len(), 2);
}
