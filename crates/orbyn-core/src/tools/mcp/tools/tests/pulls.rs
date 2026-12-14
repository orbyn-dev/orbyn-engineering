use super::*;

#[tokio::test]
async fn pull_request_tools_refuse_bad_arguments_before_the_forge() {
    let w = pull_world().await;
    for (name, args, wanted) in [
        (
            "orbyn_pull_request_list",
            json!({ "state": "draft" }),
            "state must be open, closed, merged or all.",
        ),
        (
            "orbyn_pull_request_list",
            json!({ "state": 7 }),
            "state must be open, closed, merged or all.",
        ),
        (
            "orbyn_pull_request_list",
            json!({ "limit": -1 }),
            "limit must be a whole number.",
        ),
        (
            "orbyn_pull_request_list",
            json!({ "limit": 1.5 }),
            "limit must be a whole number.",
        ),
        ("orbyn_pull_request_read", json!({}), "number is required."),
        (
            "orbyn_pull_request_read",
            json!({ "number": 0 }),
            "number must be a pull request number.",
        ),
        (
            "orbyn_pull_request_checks",
            json!({ "number": 5_000_000_000u64 }),
            "number must be a pull request number.",
        ),
    ] {
        let (text, error) = w.call_text(name, args).await;
        assert!(error, "{name} answered {text}");
        assert_eq!(text, wanted, "{name}");
    }
}

#[test]
fn pull_filters_default_to_open_and_limits_are_bounded() {
    assert_eq!(pull_filter(&json!({})).unwrap().state, "open");
    assert_eq!(
        pull_filter(&json!({ "state": null })).unwrap().state,
        "open"
    );
    for state in ["open", "closed", "merged", "all"] {
        assert_eq!(
            pull_filter(&json!({ "state": state })).unwrap().state,
            state
        );
    }

    assert_eq!(pull_limit(&json!({})).unwrap(), 30);
    assert_eq!(pull_limit(&json!({ "limit": null })).unwrap(), 30);
    assert_eq!(pull_limit(&json!({ "limit": 0 })).unwrap(), 0);
    assert_eq!(pull_limit(&json!({ "limit": 50 })).unwrap(), 50);
    assert_eq!(pull_limit(&json!({ "limit": 51 })).unwrap(), 50);
    assert_eq!(pull_limit(&json!({ "limit": u64::MAX })).unwrap(), 50);
}

#[test]
fn a_pull_list_keeps_only_the_agent_facing_fields() {
    let pulls = vec![a_pull(7), a_pull(8)];
    let answer = pull_list_value(&pulls, 1);
    assert_eq!(answer["note"], PULL_NOTE);
    let listed = answer["pulls"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0],
        json!({
            "number": 7,
            "title": "Pull 7",
            "state": "open",
            "head": "feature",
            "base": "main",
            "author": "ada",
            "draft": true,
            "url": "https://github.com/acme/app/pull/7",
            "labels": ["bug", "ui"],
            "review_state": "approved",
            "checks_state": "pass",
            "updated_at": "2026-11-02T00:00:00Z",
        })
    );
    assert_eq!(listed[0].as_object().unwrap().len(), 12);
    assert!(listed[0].get("checks").is_none());

    let all = pull_list_value(&pulls, 50);
    assert_eq!(all["pulls"].as_array().unwrap().len(), 2);
    let none = pull_list_value(&pulls, 0);
    assert!(none["pulls"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_pull_detail_cleans_and_cuts_the_body_and_keeps_no_raw_blobs() {
    let w = pull_world().await;
    let detail = a_pull_detail();
    let answer = pull_detail_value(&detail, w.core.issue_body_for_tool(&detail.body));
    assert_eq!(answer["number"], 7);
    assert_eq!(answer["title"], "Pull 7");
    assert_eq!(answer["state"], "open");
    assert_eq!(answer["head"], "feature");
    assert_eq!(answer["base"], "main");
    assert_eq!(answer["author"], "ada");
    assert_eq!(answer["draft"], true);
    assert_eq!(answer["url"], "https://github.com/acme/app/pull/7");
    assert_eq!(answer["labels"], json!(["bug", "ui"]));
    assert_eq!(answer["review_state"], "approved");
    assert_eq!(answer["checks_state"], "pass");
    assert!(answer.get("updated_at").is_none());
    assert_eq!(answer["mergeable"], "mergeable");
    assert_eq!(answer["head_sha"], "abc123");
    assert_eq!(answer["base_sha"], "def456");
    assert_eq!(answer["additions"], 3);
    assert_eq!(answer["deletions"], 2);
    assert_eq!(answer["changed_files"], 1);
    assert_eq!(answer["reviewers"], json!(["sam"]));
    assert_eq!(answer["note"], PULL_NOTE);
    assert_eq!(answer.as_object().unwrap().len(), 20);
    assert!(answer.get("comments").is_none());
    assert!(answer.get("checks").is_none());
    assert!(!answer.to_string().contains("forge comment text"));
    assert!(!answer.to_string().contains("forge check text"));
    let body = answer["body"].as_str().unwrap();
    assert!(!body.contains("<<<ISSUE TEXT"), "{body}");
    assert!(!body.contains("ISSUE TEXT>>>"), "{body}");
    assert!(body.contains("Keep"), "{body}");

    let mut long = a_pull_detail();
    long.body = "x".repeat(20 * 1024);
    let answer = pull_detail_value(&long, w.core.issue_body_for_tool(&long.body));
    let body = answer["body"].as_str().unwrap();
    assert_eq!(body.len(), 16 * 1024);
    assert!(body.bytes().all(|byte| byte == b'x'));
}

#[test]
fn pull_checks_drop_the_forges_description() {
    let checks = vec![
        PullCheck {
            blocking: None,
            action_selector: None,
            can_view_log: None,
            can_rerun: None,
            name: "ci".into(),
            state: "pass".into(),
            workflow: Some("build".into()),
            url: Some("https://github.com/acme/app/actions/1".into()),
            description: Some("forge-only text".into()),
        },
        PullCheck {
            blocking: Some(false),
            action_selector: Some("forgejo-job-opaque".into()),
            can_view_log: Some(true),
            can_rerun: Some(false),
            name: "lint".into(),
            state: "fail".into(),
            workflow: None,
            url: None,
            description: None,
        },
    ];
    let answer = pull_checks_value(7, &checks);
    assert_eq!(
        answer,
        json!({
            "number": 7,
            "checks": [
                {
                    "name": "ci",
                    "state": "pass",
                    "workflow": "build",
                    "url": "https://github.com/acme/app/actions/1",
                },
                {
                    "name": "lint",
                    "blocking": false,
                    "action_selector": "forgejo-job-opaque",
                    "can_view_log": true,
                    "can_rerun": false,
                    "state": "fail",
                    "workflow": null,
                    "url": null,
                },
            ],
            "note": PULL_NOTE,
        })
    );
    assert!(answer["checks"][0].get("description").is_none());
}

#[test]
fn pull_write_tools_do_not_expose_forbidden_arguments() {
    let update = TOOLS
        .iter()
        .find(|tool| tool.name == "orbyn_pull_request_update")
        .unwrap();
    assert!(
        !update
            .args
            .iter()
            .any(|(name, _)| *name == "base" || *name == "maintainer_can_modify"),
        "the update tool must not offer a base change"
    );
    let merge = TOOLS
        .iter()
        .find(|tool| tool.name == "orbyn_pull_request_merge")
        .unwrap();
    assert!(
        !merge
            .args
            .iter()
            .any(|(name, _)| *name == "auto" || *name == "subject" || *name == "body"),
        "the merge tool must not offer auto, a subject or a body"
    );
}

#[tokio::test]
async fn pull_write_tools_refuse_bad_arguments_before_the_forge() {
    let w = pull_world().await;
    let too_long_body = "x".repeat(MAX_PULL_COMMENT_BYTES + 1);
    let long_reply = "a".repeat(MAX_REPLY_TO_CHARS + 1);
    let long_title = "t".repeat(MAX_PULL_TITLE_CHARS + 1);
    for (name, args, wanted) in [
        (
            "orbyn_pull_request_comment",
            json!({}),
            "number is required",
        ),
        (
            "orbyn_pull_request_comment",
            json!({ "number": 7, "body": "   " }),
            "body is required",
        ),
        (
            "orbyn_pull_request_comment",
            json!({ "number": 7, "body": too_long_body }),
            "body is at most 64 KiB",
        ),
        (
            "orbyn_pull_request_comment",
            json!({ "number": 7, "body": "ok", "reply_to": "not/a/thread" }),
            "reply_to",
        ),
        (
            "orbyn_pull_request_comment",
            json!({ "number": 7, "body": "ok", "reply_to": long_reply }),
            "reply_to",
        ),
        ("orbyn_pull_request_update", json!({}), "number is required"),
        (
            "orbyn_pull_request_update",
            json!({ "number": 7 }),
            "Name at least one of title, body or draft.",
        ),
        (
            "orbyn_pull_request_update",
            json!({ "number": 7, "base": "release" }),
            "Name at least one of title, body or draft.",
        ),
        (
            "orbyn_pull_request_update",
            json!({ "number": 7, "title": "one\ntwo" }),
            "one line",
        ),
        (
            "orbyn_pull_request_update",
            json!({ "number": 7, "title": long_title }),
            "at most 256",
        ),
    ] {
        let (text, error) = w.call_text(name, args).await;
        assert!(error, "{name} answered {text}");
        assert!(text.contains(wanted), "{name}: {text}");
    }
}

#[tokio::test]
async fn pull_review_and_merge_refuse_bad_arguments_before_the_forge() {
    let w = pull_world().await;
    let too_long_body = "x".repeat(MAX_PULL_COMMENT_BYTES + 1);
    for (name, args, wanted) in [
        (
            "orbyn_pull_request_review",
            json!({ "number": 7 }),
            "event is required",
        ),
        (
            "orbyn_pull_request_review",
            json!({ "number": 7, "event": "approve_all" }),
            "event must be",
        ),
        (
            "orbyn_pull_request_review",
            json!({ "number": 7, "event": "request_changes" }),
            "body is required",
        ),
        (
            "orbyn_pull_request_review",
            json!({ "number": 7, "event": "comment" }),
            "body is required",
        ),
        (
            "orbyn_pull_request_review",
            json!({ "number": 7, "event": "comment", "body": "   " }),
            "body is required",
        ),
        (
            "orbyn_pull_request_review",
            json!({ "number": 7, "event": "approve", "body": too_long_body }),
            "body is at most 64 KiB",
        ),
        (
            "orbyn_pull_request_merge",
            json!({ "method": "merge", "head_sha": "abc1234" }),
            "number is required",
        ),
        (
            "orbyn_pull_request_merge",
            json!({ "number": 7, "method": "auto", "head_sha": "abc1234" }),
            "method must be",
        ),
        (
            "orbyn_pull_request_merge",
            json!({ "number": 7, "method": "merge" }),
            "head_sha is required",
        ),
        (
            "orbyn_pull_request_merge",
            json!({ "number": 7, "method": "merge", "head_sha": "not-a-sha" }),
            "7 to 64 hex",
        ),
        (
            "orbyn_pull_request_merge",
            json!({ "number": 7, "method": "merge", "head_sha": "abc123" }),
            "7 to 64 hex",
        ),
        (
            "orbyn_pull_request_merge",
            json!({ "number": 7, "method": "merge", "head_sha": "abc1234", "delete_branch": "yes" }),
            "delete_branch must be",
        ),
    ] {
        let (text, error) = w.call_text(name, args).await;
        assert!(error, "{name} answered {text}");
        assert!(text.contains(wanted), "{name}: {text}");
    }
}
