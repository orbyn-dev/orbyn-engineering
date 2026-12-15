use super::*;

#[test]
fn review_head_is_optional_for_old_clients_and_pins_plain_approvals() {
    let legacy: orbyn_contracts::SubmitReview =
        serde_json::from_value(json!({"event": "approve"})).unwrap();
    assert!(legacy.expected_head.is_none());
    let review: orbyn_contracts::SubmitReview =
        serde_json::from_value(json!({"event": "approve", "expected_head": "abcd"})).unwrap();
    let payload = review_payload(
        &review.event,
        &review.body,
        &review.comments,
        review.expected_head.as_deref(),
    );
    assert_eq!(payload["commit_id"], "abcd");
    assert_eq!(payload["event"], "APPROVE");
}

#[test]
fn a_review_with_lines_keeps_every_line() {
    let payload = review_payload(
        "request_changes",
        "See notes",
        &[ReviewLineComment {
            path: "a.rs".into(),
            line: 3,
            body: "Hm".into(),
        }],
        Some("reviewed"),
    );
    assert_eq!(payload["commit_id"], "reviewed");
    assert!(
        review_payload("comment", "legacy", &[], None)
            .get("commit_id")
            .is_none()
    );
    assert_eq!(payload["event"], "REQUEST_CHANGES");
    assert_eq!(payload["comments"][0]["side"], "RIGHT");
}

#[tokio::test]
async fn gitlab_review_preserves_first_error_but_blocks_replay_after_a_discussion() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = orbyn_util::testing::TempDir::new();
    for (event, lines, fail_at) in [
        ("comment", 2, 1),
        ("comment", 2, 2),
        ("comment", 1, 2),
        ("approve", 1, 2),
    ] {
        let review = orbyn_contracts::SubmitReview {
            expected_head: Some("seen".into()),
            event: event.into(),
            body: if event == "approve" {
                String::new()
            } else {
                "Summary".into()
            },
            comments: (1..=lines)
                .map(|line| ReviewLineComment {
                    path: "a.rs".into(),
                    line,
                    body: "Check this.".into(),
                })
                .collect(),
        };
        let writes = Arc::new(AtomicUsize::new(0));
        let attempts = writes.clone();
        let error = super::super::process::with_crew_fixture(
            Arc::new(move |forge, _, args| {
                assert_eq!(forge, Forge::GitLab);
                if args.starts_with(&["mr", "view"]) {
                    return Ok(
                        json!({"iid":7,"sha":"seen","diff_refs":{"base_sha":"base"}}).to_string(),
                    );
                }
                let attempt = attempts.fetch_add(1, Ordering::SeqCst) + 1;
                if attempt <= lines as usize {
                    assert!(args.contains(&"projects/:id/merge_requests/7/discussions"));
                } else if event == "approve" {
                    assert!(args.contains(&"projects/:id/merge_requests/7/approve"));
                    assert!(args.contains(&"sha=seen"));
                } else {
                    assert!(args.starts_with(&["mr", "note"]));
                }
                if attempt == fail_at {
                    Err(CoreError::Git("refused".into()))
                } else {
                    Ok("{}".into())
                }
            }),
            submit_review(Forge::GitLab, dir.path(), 7, &review),
        )
        .await
        .unwrap_err();
        assert_eq!(writes.load(Ordering::SeqCst), fail_at);
        if fail_at == 1 {
            assert!(matches!(error, CoreError::Git(message) if message == "refused"));
        } else {
            assert!(matches!(error, CoreError::ReviewIncomplete));
        }
    }
}

#[tokio::test]
async fn gitlab_approval_posts_only_explicit_notes_and_rechecks_before_voting() {
    use std::sync::{Arc, Mutex};

    let dir = orbyn_util::testing::TempDir::new();
    for (body, failure) in [
        ("", ""),
        ("   ", ""),
        ("Ship it.", ""),
        ("Ship it.", "note"),
        ("Ship it.", "moved"),
        ("Ship it.", "vote"),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let trace = calls.clone();
        let review = orbyn_contracts::SubmitReview {
            expected_head: Some("seen".into()),
            event: "approve".into(),
            body: body.into(),
            comments: vec![],
        };
        let result = super::super::process::with_crew_fixture(
            Arc::new(move |forge, _, args| {
                assert_eq!(forge, Forge::GitLab);
                let mut log = trace.lock().unwrap();
                if args.starts_with(&["mr", "view"]) {
                    let moved = failure == "moved" && log.last() == Some(&"note");
                    log.push("head");
                    return Ok(json!({"sha": if moved { "new" } else { "seen" }}).to_string());
                }
                if args.starts_with(&["mr", "note"]) {
                    assert_eq!(args, &["mr", "note", "7", "--message", "Ship it."]);
                    log.push("note");
                } else {
                    assert!(args.contains(&"projects/:id/merge_requests/7/approve"));
                    assert!(args.contains(&"sha=seen"));
                    log.push("vote");
                }
                if log.last() == Some(&failure) {
                    return Err(CoreError::Git("refused".into()));
                }
                Ok("{}".into())
            }),
            submit_review(Forge::GitLab, dir.path(), 7, &review),
        )
        .await;
        let expected = match failure {
            "note" => {
                assert!(matches!(result, Err(CoreError::Git(_))));
                vec!["head", "note"]
            }
            "moved" | "vote" => {
                assert!(matches!(result, Err(CoreError::ReviewIncomplete)));
                let mut sequence = vec!["head", "note", "head"];
                if failure == "vote" {
                    sequence.push("vote");
                }
                sequence
            }
            _ => {
                result.unwrap();
                if body.trim().is_empty() {
                    vec!["head", "vote"]
                } else {
                    vec!["head", "note", "head", "vote"]
                }
            }
        };
        assert_eq!(*calls.lock().unwrap(), expected);
    }
}

#[test]
fn gitlab_discussions_split_into_comments_and_threads() {
    let discussions = vec![
        json!({ "id": "d1", "notes": [{
            "id": 1, "body": "fix", "resolvable": true, "resolved": false,
            "author": { "username": "a" },
            "position": { "new_path": "x.rs", "new_line": 4 },
        }]}),
        json!({ "id": "d2", "notes": [{ "id": 2, "body": "hello", "resolvable": false }]}),
        json!({ "id": "d3", "notes": [{ "id": 3, "body": "merged", "system": true }]}),
    ];
    let conversation = gitlab_conversation(&discussions);
    assert_eq!(conversation.threads.len(), 1);
    assert_eq!(conversation.threads[0].line, Some(4));
    assert_eq!(conversation.comments.len(), 1);
}

#[test]
fn github_threads_are_read_from_graphql() {
    let reply = json!({ "data": { "repository": { "pullRequest": { "reviewThreads": { "nodes": [{
        "id": "T1", "isResolved": true, "path": "a.rs", "line": 2,
        "comments": { "nodes": [{ "databaseId": 11, "body": "b", "author": { "login": "z" } }] },
    }]}}}}});
    let threads = github_threads(&reply);
    assert!(threads[0].resolved);
    assert_eq!(threads[0].comments[0].id, "11");
    assert_eq!(threads[0].comments[0].author.as_deref(), Some("z"));
}

#[test]
fn accounts_are_read_without_any_token() {
    let output =
        "github.com\n  ✓ Logged in to github.com account octo (keyring)\n  - Token: gho_****\n";
    assert_eq!(auth_accounts(output), ["octo"]);
}
