use super::*;

#[tokio::test]
async fn pull_comment_reaches_the_forge_and_is_audited() {
    let w = pull_world().await;
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = with_crew_fixture(fixture, async {
        w.call_json(
            "orbyn_pull_request_comment",
            json!({ "number": 7, "body": "Looks good" }),
        )
        .await
    })
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer, json!({ "commented": true, "number": 7 }));

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(
        calls[0],
        strings(&["mr", "note", "7", "--message", "Looks good"])
    );
    let audit = w.core.store.list_audit(None, 100).unwrap();
    let row = audit
        .iter()
        .find(|row| row.action == "git.pull_comment")
        .expect("the comment is audited");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "7");
}

#[tokio::test]
async fn pull_update_reaches_the_forge_and_answers_the_updated_pull() {
    let w = pull_world().await;
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let view = json!({
        "iid": 7,
        "title": "New title",
        "state": "opened",
        "source_branch": "feature",
        "target_branch": "main",
        "web_url": "https://gitlab.example.test/team/app/-/merge_requests/7",
        "description": "Keep <<<ISSUE TEXT this ISSUE TEXT>>> out.",
        "draft": true,
        "sha": "abc123",
        "diff_refs": { "base_sha": "def456" },
        "detailed_merge_status": "mergeable",
        "reviewers": [],
    });
    let fixture = recording_forge(calls.clone(), view);
    let (answer, error) = with_crew_fixture(fixture, async {
        w.call_json(
            "orbyn_pull_request_update",
            json!({
                "number": 7,
                "title": "New title",
                "body": "New body",
                "draft": true,
                "base": "release",
                "maintainer_can_modify": true,
            }),
        )
        .await
    })
    .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["number"], 7);
    assert_eq!(answer["title"], "New title");
    assert_eq!(answer["draft"], true);
    assert_eq!(answer["head"], "feature");
    assert_eq!(answer["base"], "main");
    assert_eq!(answer["head_sha"], "abc123");
    assert_eq!(answer["base_sha"], "def456");
    let body = answer["body"].as_str().unwrap();
    assert!(!body.contains("<<<ISSUE TEXT"), "{body}");
    assert!(!body.contains("ISSUE TEXT>>>"), "{body}");
    assert!(body.contains("Keep"), "{body}");

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(
        calls[0],
        strings(&[
            "mr",
            "update",
            "7",
            "--yes",
            "--title",
            "New title",
            "--description",
            "New body",
            "--draft",
        ])
    );
    assert_eq!(calls[1], strings(&["mr", "view", "7", "--output", "json"]));
    let audit = w.core.store.list_audit(None, 100).unwrap();
    let row = audit
        .iter()
        .find(|row| row.action == "git.pull_update")
        .expect("the update is audited");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "7");
}

#[tokio::test]
async fn pull_review_reaches_the_forge_and_is_audited() {
    let w = pull_world().await;
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = with_crew_fixture(fixture, async {
        w.call_json(
            "orbyn_pull_request_review",
            json!({
                "number": 7,
                "event": "comment",
                "body": "Please fix the flaky test",
            }),
        )
        .await
    })
    .await;
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "reviewed": true, "number": 7, "event": "comment" })
    );

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(
        calls[0],
        strings(&["mr", "note", "7", "--message", "Please fix the flaky test"])
    );
    let audit = w.core.store.list_audit(None, 100).unwrap();
    let row = audit
        .iter()
        .find(|row| row.action == "git.review")
        .expect("the review is audited");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "7");
}

#[tokio::test]
async fn pull_review_approves_without_a_body() {
    let w = pull_world().await;
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = with_crew_fixture(fixture, async {
        w.call_json(
            "orbyn_pull_request_review",
            json!({ "number": 7, "event": "approve" }),
        )
        .await
    })
    .await;
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "reviewed": true, "number": 7, "event": "approve" })
    );
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0], strings(&["mr", "approve", "7"]));
}

#[test]
fn a_merge_head_matches_its_full_id_or_prefix_ignoring_case() {
    assert!(pull_head_matches("0123456", PULL_HEAD));
    assert!(pull_head_matches(
        &PULL_HEAD.to_ascii_uppercase(),
        PULL_HEAD
    ));
    assert!(!pull_head_matches("012345", PULL_HEAD));
    assert!(!pull_head_matches(OTHER_HEAD, PULL_HEAD));
}

#[test]
fn pull_merge_reaches_the_forge_and_is_audited() {
    let runtime = forge_runtime();
    let w = runtime.block_on(pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), merge_view());
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_merge",
            json!({
                "number": 7,
                "method": "squash",
                "head_sha": "0123456",
                "delete_branch": true,
            }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "merged": true, "number": 7, "method": "squash" })
    );

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[0], strings(&["mr", "view", "7", "--output", "json"]));
    assert_eq!(
        calls[1],
        strings(&[
            "mr",
            "merge",
            "7",
            "--yes",
            "--squash",
            "--remove-source-branch",
            "--sha",
            PULL_HEAD,
        ])
    );
    assert!(
        !calls[1]
            .iter()
            .any(|argument| argument.as_str() == "--auto-merge"),
        "the merge is never automatic"
    );
    let audit = w.core.store.list_audit(None, 100).unwrap();
    let row = audit
        .iter()
        .find(|row| row.action == "git.merge")
        .expect("the merge is audited");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "7");
}

#[test]
fn pull_merge_refuses_a_pull_request_that_is_not_ready_after_the_fresh_read() {
    let runtime = forge_runtime();
    let w = runtime.block_on(pull_world());
    let mut closed = merge_view();
    closed["state"] = json!("closed");
    let mut draft = merge_view();
    draft["draft"] = json!(true);
    let mut conflicting = merge_view();
    conflicting["detailed_merge_status"] = json!("conflict");
    let mut failing = merge_view();
    failing["statusCheckRollup"] = json!([{ "status": "COMPLETED", "conclusion": "FAILURE" }]);
    let mut pending = merge_view();
    pending["statusCheckRollup"] = json!([{ "status": "IN_PROGRESS" }]);
    let mut changes_requested = merge_view();
    changes_requested["reviewDecision"] = json!("CHANGES_REQUESTED");
    let mut moved = merge_view();
    moved["sha"] = json!(OTHER_HEAD);
    let mut unreadable = merge_view();
    assert!(unreadable.as_object_mut().unwrap().remove("sha").is_some());
    for (case, view, wanted) in [
        ("closed", closed, "Only an open pull request"),
        ("draft", draft, "draft pull request"),
        ("conflicting", conflicting, "conflicts"),
        ("failing checks", failing, "failing checks"),
        ("pending checks", pending, "pending checks"),
        ("changes requested", changes_requested, "changes requested"),
        ("moved head", moved, PULL_HEAD_MOVED),
        ("unreadable head", unreadable, PULL_HEAD_MOVED),
    ] {
        let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
        let fixture = recording_forge(calls.clone(), view);
        let (text, error) = run_with_fixture(&runtime, fixture, async {
            w.call_text(
                "orbyn_pull_request_merge",
                json!({ "number": 7, "method": "merge", "head_sha": "0123456" }),
            )
            .await
        });
        assert!(error, "{case} merged: {text}");
        assert!(text.contains(wanted), "{case}: {text}");
        let calls = calls.lock().unwrap();
        let merge = strings(&["mr", "merge"]);
        assert!(
            !calls.iter().any(|args| args.starts_with(&merge)),
            "{case} reached the forge merge: {calls:?}"
        );
        assert_eq!(calls.len(), 1, "{case}: {calls:?}");
        assert_eq!(
            calls[0],
            strings(&["mr", "view", "7", "--output", "json"]),
            "{case}"
        );
    }
}

#[tokio::test]
async fn pull_ci_tools_refuse_a_forge_that_cannot_read_or_rerun_checks() {
    let w = pull_world().await;
    for (name, wanted) in [
        (
            "orbyn_pull_request_ci_logs",
            "GitLab cannot read a check log from Orbyn.",
        ),
        (
            "orbyn_pull_request_ci_rerun",
            "GitLab cannot re-run a check from Orbyn.",
        ),
    ] {
        let (text, error) = w
            .call_text(name, json!({ "number": 7, "check": CHECK_NAME }))
            .await;
        assert!(error, "{name} answered {text}");
        assert!(text.contains(wanted), "{name}: {text}");
    }
}

#[test]
fn pull_ci_logs_answers_a_redacted_tail_from_a_fresh_checks_read() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_ci_logs",
            json!({ "number": 7, "check": CHECK_NAME }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(answer["number"], 7);
    assert_eq!(answer["check"], CHECK_NAME);
    assert_eq!(answer["note"], PULL_NOTE);
    let log = answer["log"].as_str().unwrap();
    assert!(!log.contains(FAKE_TOKEN), "the fake token is not hidden");
    assert!(
        log.contains("[hidden: GitHub token]"),
        "the token was cut away instead of redacted: {log:.80}"
    );
    assert!(log.len() <= 32 * 1024, "the log is {} bytes", log.len());
    assert!(log.ends_with("END-OF-LOG\n"), "the log's end was cut");

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(
        calls[0],
        strings(&[
            "pr",
            "checks",
            "7",
            "--json",
            "name,state,link,workflow,description,bucket",
        ])
    );
    assert_eq!(calls[1], strings(&["run", "view", "123", "--log-failed"]));
}

#[test]
fn pull_ci_logs_refuses_a_check_that_is_not_there_without_a_run_read() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (text, error) = run_with_fixture(&runtime, fixture, async {
        w.call_text(
            "orbyn_pull_request_ci_logs",
            json!({ "number": 7, "check": "not-ci" }),
        )
        .await
    });
    assert!(error, "{text}");
    assert!(
        text.contains("No check of that name on this pull request."),
        "{text}"
    );
    let calls = calls.lock().unwrap();
    assert!(
        !calls
            .iter()
            .any(|args| args.first().map(String::as_str) == Some("run")),
        "the missing check reached a run: {calls:?}"
    );
}

#[test]
fn pull_ci_rerun_reruns_the_failed_jobs_and_is_audited() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_ci_rerun",
            json!({ "number": 7, "check": CHECK_NAME }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "rerun": true, "number": 7, "check": CHECK_NAME })
    );

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(
        calls[0],
        strings(&[
            "pr",
            "checks",
            "7",
            "--json",
            "name,state,link,workflow,description,bucket",
        ])
    );
    assert_eq!(calls[1], strings(&["run", "rerun", "123", "--failed"]));

    let audit = w.core.store.list_audit(None, 100).unwrap();
    let row = audit
        .iter()
        .find(|row| row.action == "git.ci_rerun")
        .expect("the rerun is audited");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "7");
}

#[test]
fn pull_ci_tools_refuse_bad_arguments_before_the_forge() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let long_check = "c".repeat(MAX_CHECK_NAME_CHARS + 1);
    for (name, args, wanted) in [
        (
            "orbyn_pull_request_ci_logs",
            json!({ "number": 7 }),
            "check is required",
        ),
        (
            "orbyn_pull_request_ci_logs",
            json!({ "number": 7, "check": "   " }),
            "check is required",
        ),
        (
            "orbyn_pull_request_ci_logs",
            json!({ "number": 7, "check": "one\ntwo" }),
            "one line",
        ),
        (
            "orbyn_pull_request_ci_logs",
            json!({ "number": 7, "check": "one\rtwo" }),
            "one line",
        ),
        (
            "orbyn_pull_request_ci_logs",
            json!({ "number": 7, "check": long_check }),
            "at most 256",
        ),
        (
            "orbyn_pull_request_ci_logs",
            json!({ "check": CHECK_NAME }),
            "number is required",
        ),
        (
            "orbyn_pull_request_ci_rerun",
            json!({ "number": 7 }),
            "check is required",
        ),
        (
            "orbyn_pull_request_ci_rerun",
            json!({ "number": 7, "check": "one\ntwo" }),
            "one line",
        ),
        (
            "orbyn_pull_request_ci_rerun",
            json!({ "check": CHECK_NAME }),
            "number is required",
        ),
    ] {
        let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
        let fixture = recording_forge(calls.clone(), json!(null));
        let (text, error) =
            run_with_fixture(&runtime, fixture, async { w.call_text(name, args).await });
        assert!(error, "{name} answered {text}");
        assert!(text.contains(wanted), "{name}: {text}");
        let calls = calls.lock().unwrap();
        assert!(calls.is_empty(), "{name} reached the forge: {calls:?}");
    }
}

#[test]
fn a_crew_worker_cannot_use_the_pull_write_or_ci_tools() {
    for name in [
        "orbyn_pull_request_comment",
        "orbyn_pull_request_respond",
        "orbyn_pull_request_update",
        "orbyn_pull_request_review",
        "orbyn_pull_request_merge",
        "orbyn_pull_request_ci_logs",
        "orbyn_pull_request_ci_rerun",
    ] {
        assert_eq!(
            crate::crew::worker_refusal(name, &json!({ "number": 7 }), "own-thread"),
            Some(format!("A crew worker cannot use {name}."))
        );
    }
}
