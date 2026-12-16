use super::*;

#[test]
fn pull_respond_refuses_bad_arguments_before_the_forge() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let too_long_body = "x".repeat(MAX_PULL_COMMENT_BYTES + 1);
    let long_thread = "t".repeat(MAX_REPLY_TO_CHARS + 1);
    for (args, wanted) in [
        (
            json!({ "number": 7, "resolved": true }),
            "thread is required",
        ),
        (
            json!({ "number": 7, "thread": "  ", "resolved": true }),
            "thread is required",
        ),
        (
            json!({ "number": 7, "thread": "not/a/thread", "resolved": true }),
            "thread must be a review thread id",
        ),
        (
            json!({ "number": 7, "thread": long_thread, "resolved": true }),
            "thread must be a review thread id",
        ),
        (
            json!({ "number": 7, "thread": "T:1", "resolved": true }),
            "thread must be a review thread id",
        ),
        (
            json!({ "number": 7, "thread": 123, "resolved": true }),
            "thread must be a string",
        ),
        (
            json!({ "number": 7, "thread": "T1" }),
            "Name a reply, a resolved value, or both.",
        ),
        (
            json!({ "number": 7, "thread": "T1", "body": "   " }),
            "body must not be blank",
        ),
        (
            json!({ "number": 7, "thread": "T1", "body": too_long_body }),
            "body is at most 64 KiB",
        ),
        (
            json!({ "number": 7, "thread": "T1", "body": "ok", "resolved": "yes" }),
            "resolved must be true or false",
        ),
        (
            json!({ "thread": "T1", "resolved": true }),
            "number is required",
        ),
    ] {
        let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
        let fixture = recording_forge(calls.clone(), json!(null));
        let (text, error) = run_with_fixture(&runtime, fixture, async {
            w.call_text("orbyn_pull_request_respond", args).await
        });
        assert!(error, "answered {text}");
        assert!(text.contains(wanted), "{text}");
        let calls = calls.lock().unwrap();
        assert!(calls.is_empty(), "reached the forge: {calls:?}");
    }
}

#[test]
fn pull_respond_replies_to_and_resolves_a_github_review_thread() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "T1", "body": "Looks good", "resolved": true }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "number": 7, "thread": "T1", "replied": true, "resolved": true })
    );

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[0][..3], strings(&["api", "graphql", "-f"]));
    assert!(
        calls[0]
            .iter()
            .any(|argument| argument.contains("addPullRequestReviewThreadReply")),
        "{calls:?}"
    );
    assert!(
        calls[0]
            .iter()
            .any(|argument| argument == "pullRequestReviewThreadId=T1"),
        "{calls:?}"
    );
    assert!(
        calls[0]
            .iter()
            .any(|argument| argument == "body=Looks good"),
        "{calls:?}"
    );
    assert_eq!(&calls[1][..3], strings(&["api", "graphql", "-f"]));
    assert!(
        calls[1]
            .iter()
            .any(|argument| argument.contains("resolveReviewThread")),
        "{calls:?}"
    );
    assert!(
        calls[1].iter().any(|argument| argument == "id=T1"),
        "{calls:?}"
    );
    drop(calls);
    the_respond_was_gated_and_audited_once(&w, "T1");
}

#[test]
fn pull_respond_replies_through_a_gitlab_discussion() {
    let runtime = forge_runtime();
    let w = runtime.block_on(pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "d1", "body": "Thanks", "resolved": true }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "number": 7, "thread": "d1", "replied": true, "resolved": true })
    );
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(
        calls[0],
        strings(&[
            "api",
            "-X",
            "POST",
            "projects/:id/merge_requests/7/discussions/d1/notes",
            "-f",
            "body=Thanks",
        ])
    );
    assert_eq!(
        calls[1],
        strings(&[
            "api",
            "-X",
            "PUT",
            "projects/:id/merge_requests/7/discussions/d1",
            "-F",
            "resolved=true",
        ])
    );
    drop(calls);
    the_respond_was_gated_and_audited_once(&w, "d1");
}

#[test]
fn pull_respond_resolves_and_unresolves_without_a_reply() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "T1", "resolved": false }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "number": 7, "thread": "T1", "replied": false, "resolved": false })
    );
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0]
            .iter()
            .any(|argument| argument.contains("unresolveReviewThread")),
        "{calls:?}"
    );
    drop(calls);
    the_respond_was_gated_and_audited_once(&w, "T1");
}

#[test]
fn a_denied_pull_respond_answers_the_denial_and_runs_nothing() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    w.core
        .store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Deny,
                kind: ActionKind::Tool,
                pattern: "=orbyn_pull_request_respond".into(),
                engine: None,
                note: None,
            },
            "test",
        )
        .unwrap();
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (text, error) = run_with_fixture(&runtime, fixture, async {
        w.call_text(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "T1", "resolved": true }),
        )
        .await
    });
    assert!(error, "{text}");
    assert_eq!(
        text,
        "Blocked by policy: Matched rule =orbyn_pull_request_respond"
    );
    assert!(calls.lock().unwrap().is_empty(), "the forge was reached");
    let audit = w.core.store.list_audit(None, 100).unwrap();
    assert!(
        audit.iter().any(|row| {
            row.action == "action.deny" && row.target == "orbyn_pull_request_respond"
        })
    );
    assert!(
        audit
            .iter()
            .all(|row| row.action != "git.pull_thread_respond"),
        "a denied call is not audited as done"
    );
}

#[test]
fn a_resolution_that_fails_after_a_reply_says_the_reply_was_posted() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture: ForgeFixture = {
        let calls = calls.clone();
        Arc::new(move |_, _, args| {
            calls
                .lock()
                .unwrap()
                .push(args.iter().map(|arg| (*arg).to_owned()).collect());
            if args
                .iter()
                .any(|argument| argument.contains("resolveReviewThread"))
            {
                Err(CoreError::Git(
                    "HTTP 403: Resource not accessible by integration".into(),
                ))
            } else {
                Ok(String::new())
            }
        })
    };
    let (text, error) = run_with_fixture(&runtime, fixture, async {
        w.call_text(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "T1", "body": "Thanks", "resolved": true }),
        )
        .await
    });
    assert!(error, "{text}");
    assert!(text.contains("The reply was posted"), "{text}");
    assert!(text.contains("HTTP 403"), "{text}");
    assert!(text.contains("Retry without body"), "{text}");
    assert_eq!(calls.lock().unwrap().len(), 2, "the reply was not retried");
}

#[test]
fn pull_respond_replies_without_touching_the_thread_state() {
    let runtime = forge_runtime();
    let w = runtime.block_on(github_pull_world());
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "T1", "body": "Looks good" }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({ "number": 7, "thread": "T1", "replied": true, "resolved": null })
    );
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls.len(),
        1,
        "a reply alone sends one mutation: {calls:?}"
    );
    assert!(
        calls[0]
            .iter()
            .any(|argument| argument.contains("addPullRequestReviewThreadReply")),
        "{calls:?}"
    );
    drop(calls);
    the_respond_was_gated_and_audited_once(&w, "T1");
}

#[test]
fn azure_respond_replies_to_the_root_comment_of_the_selected_thread() {
    let runtime = forge_runtime();
    let w = runtime.block_on(issue_world_at(
        false,
        "https://dev.azure.com/org/project/_git/app",
    ));
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    let fixture: ForgeFixture = Arc::new(move |_, _, args| {
        let arg = |name: &str| {
            args.windows(2)
                .find(|pair| pair[0] == name)
                .map(|pair| pair[1])
                .unwrap()
        };
        recorded
            .lock()
            .unwrap()
            .push(args.iter().map(|arg| (*arg).to_owned()).collect());
        assert_eq!(arg("--organization"), "https://dev.azure.com/org");
        if arg("--resource") == "repositories" {
            return Ok(
                json!({"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","name":"app",
                "project":{"id":"11111111-2222-3333-4444-555555555555","name":"project"}})
                .to_string(),
            );
        }
        assert!(args.contains(&"pullRequestId=7"));
        assert!(args.contains(&"threadId=19"));
        match (arg("--http-method"), arg("--resource")) {
            ("GET", "pullRequestThreads") => Ok(json!({"id":19,"comments":[
                {"id":8,"parentCommentId":3},{"id":3,"parentCommentId":0}
            ]})
            .to_string()),
            ("POST", "pullRequestThreadComments") => {
                let body: Value =
                    serde_json::from_slice(&std::fs::read(arg("--in-file")).unwrap()).unwrap();
                assert_eq!(
                    body,
                    json!({"parentCommentId":3,"content":"Thanks","commentType":"text"})
                );
                Ok(json!({"id":9}).to_string())
            }
            _ => panic!("unexpected Azure request: {args:?}"),
        }
    });
    let (answer, error) = run_with_fixture(&runtime, fixture, async {
        w.call_json(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "19", "body": "Thanks" }),
        )
        .await
    });
    assert!(!error, "{answer}");
    assert_eq!(
        answer,
        json!({"number":7,"thread":"19","replied":true,"resolved":null})
    );
    assert_eq!(calls.lock().unwrap().len(), 3);
    the_respond_was_gated_and_audited_once(&w, "19");
}

#[test]
fn a_forge_without_review_threads_says_it_cannot_reply() {
    let runtime = forge_runtime();
    let w = runtime.block_on(issue_world_at(false, "https://bitbucket.org/org/app.git"));
    let calls: RecordedForgeCalls = Arc::new(Mutex::new(Vec::new()));
    let fixture = recording_forge(calls.clone(), json!(null));
    let (text, error) = run_with_fixture(&runtime, fixture, async {
        w.call_text(
            "orbyn_pull_request_respond",
            json!({ "number": 7, "thread": "T1", "body": "Thanks" }),
        )
        .await
    });
    assert!(error, "{text}");
    assert_eq!(
        text,
        "Bitbucket cannot reply to a review thread from Orbyn."
    );
    assert!(calls.lock().unwrap().is_empty(), "the forge was reached");
}

/// The respond tool was allowed once by the gate, and its write has exactly one audit row after
/// that allow.
fn the_respond_was_gated_and_audited_once(w: &IssueWorld, thread: &str) {
    let audit = w.core.store.list_audit(None, 100).unwrap();
    let allows: Vec<usize> = audit
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row.action == "action.allow" && row.target == "orbyn_pull_request_respond"
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(allows.len(), 1, "the gate allowed the tool once");
    let writes: Vec<&AuditEvent> = audit
        .iter()
        .filter(|row| row.action == "git.pull_thread_respond")
        .collect();
    assert_eq!(writes.len(), 1, "one write, one audit row");
    assert_eq!(writes[0].actor, "engine:alpha");
    assert_eq!(writes[0].target, thread);
    let allow = allows[0];
    let write = audit
        .iter()
        .position(|row| row.action == "git.pull_thread_respond")
        .unwrap();
    // The store lists audit rows newest first, so the later row has the smaller index.
    assert!(write < allow, "the write row comes after the gate's allow");
}
