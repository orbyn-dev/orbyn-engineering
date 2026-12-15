use super::*;

#[tokio::test]
async fn issue_list_reads_the_projects_own_tracker_scope() {
    let w = issue_world(true).await;
    let (answer, error) = w.call_json("orbyn_issue_list", json!({})).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["note"], ISSUE_NOTE);
    let issues = answer["issues"].as_array().unwrap();
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0]["key"], "1");
    assert_eq!(issues[0]["title"], "First issue");
    assert_eq!(issues[0]["state"]["name"], "Open");
    assert_eq!(issues[0]["labels"], json!(["bug", "ui"]));
    assert_eq!(
        issues[0]["url"],
        "https://gitlab.example.test/team/app/-/issues/1"
    );
    assert_eq!(w.reader.lists.load(Ordering::SeqCst), 1);
    assert_eq!(w.reader.lists_without_counts.load(Ordering::SeqCst), 1);
    assert_eq!(
        w.reader.scopes.lock().unwrap().first().map(String::as_str),
        Some("team/app")
    );
    let query = w.reader.query.lock().unwrap().clone().unwrap();
    assert_eq!(query.tracker, Some(TrackerKind::Gitlab));
    assert_eq!(query.state, StateFilter::Open);
    assert_eq!(query.limit, 30);

    let (answer, error) = w
        .call_json(
            "orbyn_issue_list",
            json!({ "label": "bug", "state": "all", "text": "first" }),
        )
        .await;
    assert!(!error, "{answer}");
    let query = w.reader.query.lock().unwrap().clone().unwrap();
    assert_eq!(query.labels, ["bug"]);
    assert_eq!(query.state, StateFilter::All);
    assert_eq!(query.text, "first");
}

#[tokio::test]
async fn issue_list_resolves_nested_thread_cwd_and_nested_workspace_repo() {
    let dir = TempDir::new();
    let outer = dir.path().join("my-app");
    let nested = outer.join("repo/my-app");
    let wt = outer.join("repo/my-app-wt/fix-bug");
    std::fs::create_dir_all(outer.join("skills")).unwrap();
    std::fs::write(outer.join("skills/catalog.json"), "{}").unwrap();
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    run_git(&outer, &["init", "-q", "-b", "main"]);
    run_git(
        &outer,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.test/outer/skills.git",
        ],
    );
    run_git(&nested, &["init", "-q", "-b", "main"]);
    run_git(
        &nested,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.test/team/nested-app.git",
        ],
    );
    run_git(&wt, &["init", "-q", "-b", "main"]);
    run_git(
        &wt,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.test/team/worktree-app.git",
        ],
    );

    let reader = FakeIssues::new();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.issues = true;
    config.engines.lookup_latest = false;
    config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
    config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core.issues
        .set_credentials(Credentials::new(Arc::new(MemoryBackend::default()), "test"));
    core.issues.set_source(TrackerKind::Gitlab, reader.clone());
    core.connect_issue_tracker(
        TrackerKind::Gitlab,
        ConnectTracker {
            host: Some("https://gitlab.example.test".into()),
            scope: Some("team/nested-app".into()),
            token: Some("glpat-test-token".into()),
        },
    )
    .await
    .unwrap();

    let project = core
        .store
        .add_project(NewProject {
            path: outer.to_str().unwrap(),
            name: "my-app",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();

    let call_for_cwd = |cwd: &std::path::Path, run_id: &str| {
        let core = core.clone();
        let project_id = project.id.clone();
        let cwd = cwd.to_str().unwrap().to_owned();
        let run_id = run_id.to_owned();
        async move {
            let thread = core
                .store
                .create_thread(NewThread {
                    project_id: project_id.clone(),
                    title: "nested".into(),
                    engine: "alpha".into(),
                    model: None,
                    cwd,
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: None,
                    relation: None,
                    scratch: false,
                })
                .unwrap();
            let token = core
                .mcp
                .register(McpBinding {
                    scope: RunScope {
                        run_id,
                        thread_id: thread.id.clone(),
                        project_id,
                        engine: "alpha".into(),
                        family: "alpha".into(),
                        write_scope: None,
                        mode: PermissionMode::FullAccess,
                    },
                    permission_prompt: false,
                    skills: Vec::new(),
                })
                .unwrap();
            let message = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "orbyn_issue_list", "arguments": {} }
            });
            let reply = core
                .mcp
                .handle(&token, &message)
                .await
                .unwrap()
                .expect("tools/call reply");
            let result = &reply["result"];
            let error = result["isError"].as_bool().unwrap_or(false);
            assert!(!error, "{result}");
        }
    };

    // Case 1: thread cwd points to a nested worktree checkout -> queries that checkout's origin.
    call_for_cwd(&wt, "run-wt").await;
    assert_eq!(
        reader.scopes.lock().unwrap().last().map(String::as_str),
        Some("team/worktree-app")
    );

    // Case 2: thread cwd is outer library workspace root -> resolves nested repo/<name>.
    call_for_cwd(&outer, "run-outer").await;
    assert_eq!(
        reader.scopes.lock().unwrap().last().map(String::as_str),
        Some("team/nested-app")
    );
    assert_eq!(reader.lists_without_counts.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn issue_read_removes_framing_markers_and_cuts_the_body_at_16_kib() {
    let w = issue_world(true).await;
    let (answer, error) = w.call_json("orbyn_issue_read", json!({ "key": "1" })).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["key"], "1");
    assert_eq!(answer["title"], "First issue");
    assert_eq!(answer["labels"], json!(["bug", "ui"]));
    assert_eq!(answer["note"], ISSUE_NOTE);
    let body = answer["body"].as_str().unwrap();
    assert!(!body.contains("<<<ISSUE TEXT"), "{body}");
    assert!(!body.contains("ISSUE TEXT>>>"), "{body}");
    assert!(body.contains("Keep"), "{body}");

    let (answer, error) = w.call_json("orbyn_issue_read", json!({ "key": "2" })).await;
    assert!(!error, "{answer}");
    let body = answer["body"].as_str().unwrap();
    assert_eq!(body.len(), 16 * 1024);
    assert!(body.bytes().all(|byte| byte == b'x'));
}

#[tokio::test]
async fn an_issue_link_shows_in_the_thread_and_unlink_removes_it() {
    let w = issue_world(true).await;
    let (linked, error) = w.call_json("orbyn_issue_link", json!({ "key": "1" })).await;
    assert!(!error, "{linked}");
    assert_eq!(linked, json!({ "linked": true }));

    let (answer, error) = w.call_json("orbyn_issue_thread_list", json!({})).await;
    assert!(!error, "{answer}");
    let issues = answer["issues"].as_array().unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0]["key"], "1");
    assert_eq!(issues[0]["title"], "First issue");
    assert_eq!(issues[0]["state"]["name"], "Open");
    assert_eq!(issues[0]["labels"], json!(["bug", "ui"]));

    let (unlinked, error) = w
        .call_json("orbyn_issue_unlink", json!({ "key": "1" }))
        .await;
    assert!(!error, "{unlinked}");
    assert_eq!(unlinked, json!({ "unlinked": true }));
    let (answer, error) = w.call_json("orbyn_issue_thread_list", json!({})).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["issues"], json!([]));
}

#[tokio::test]
async fn every_issue_tool_but_the_thread_list_refuses_a_project_with_no_reader() {
    let w = issue_world(false).await;
    for (name, args) in [
        ("orbyn_issue_list", json!({})),
        ("orbyn_issue_read", json!({ "key": "1" })),
        (
            "orbyn_issue_create",
            json!({ "title": "New issue", "body": "Body" }),
        ),
        (
            "orbyn_issue_comment",
            json!({ "key": "1", "body": "Looks good" }),
        ),
        (
            "orbyn_issue_set_state",
            json!({ "key": "1", "state": "Open" }),
        ),
        ("orbyn_issue_link", json!({ "key": "1" })),
        ("orbyn_issue_unlink", json!({ "key": "1" })),
    ] {
        let (text, error) = w.call_text(name, args).await;
        assert!(error, "{name} answered {text}");
        assert_eq!(text, NO_ISSUE_READER, "{name}");
        assert!(!text.contains("First issue"), "{name} leaked issue text");
    }
    // The thread's own links need no tracker to be read.
    let (answer, error) = w.call_json("orbyn_issue_thread_list", json!({})).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["issues"], json!([]));
}

#[tokio::test]
async fn an_issue_create_answers_the_new_issue_and_sends_the_contract_fields() {
    let w = issue_world(true).await;
    let body = "It breaks.\n\nCo-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";
    let args = json!({ "title": "New issue", "body": "It breaks.", "labels": ["bug"], "assignees": ["12"] });
    let (answer, error) = w.call_json("orbyn_issue_create", args).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["key"], "9");
    assert_eq!(answer["title"], "New issue");
    assert_eq!(answer["body"], body);
    assert_eq!(answer["note"], ISSUE_NOTE);
    assert_eq!(
        w.reader.writes.lock().unwrap().clone(),
        vec![
            json!({ "kind": "create", "scope": "team/app", "title": "New issue", "body": body, "labels": ["bug"], "assignees": ["12"] })
        ],
        "the tool sends the contract's fields in the project's own scope"
    );
}

#[tokio::test]
async fn an_issue_comment_answers_the_stored_comment_and_cleans_the_tracker_text() {
    let w = issue_world(true).await;
    let (answer, error) = w
        .call_json(
            "orbyn_issue_comment",
            json!({ "key": "1", "body": "Looks good." }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["id"], "900");
    assert_eq!(answer["author"]["login"], "me");
    assert_eq!(answer["created_at"], "2026-11-25T00:00:00Z");
    assert_eq!(answer["note"], ISSUE_NOTE);
    let body = answer["body"].as_str().unwrap();
    assert!(body.starts_with("Looks good."), "{body}");
    assert!(
        !body.contains("ISSUE TEXT"),
        "the framing markers are removed"
    );
    assert_eq!(body.len(), 16 * 1024, "the answer cuts the tracker's text");
    assert_eq!(
        w.reader.writes.lock().unwrap().clone(),
        vec![json!({
            "kind": "comment",
            "scope": "team/app",
            "key": "1",
            "body": "Looks good.",
        })]
    );
}

#[tokio::test]
async fn an_issue_create_refuses_fields_the_contract_refuses() {
    let w = issue_world(true).await;
    for (args, wanted) in [
        (json!({}), "title is required."),
        (
            json!({ "title": "T", "body": "x".repeat(64 * 1024 + 1) }),
            "The issue body is over 64 KiB.",
        ),
        (
            json!({ "title": "T", "labels": "bug" }),
            "labels must be a list of strings.",
        ),
        (
            json!({ "title": "T", "assignees": [12] }),
            "assignees must be a list of strings.",
        ),
        (
            json!({ "title": "T", "template": "missing" }),
            "Unknown issue template.",
        ),
    ] {
        let (text, error) = w.call_text("orbyn_issue_create", args.clone()).await;
        assert!(error, "{args} was not refused: {text}");
        assert!(text.contains(wanted), "{args}: {text}");
    }
    assert!(
        w.reader.writes.lock().unwrap().is_empty(),
        "a refused call sends no write"
    );
}

#[tokio::test]
async fn an_issue_comment_refuses_a_blank_body_and_an_unknown_key() {
    let w = issue_world(true).await;
    let (text, error) = w
        .call_text("orbyn_issue_comment", json!({ "key": "1", "body": "   " }))
        .await;
    assert!(error, "{text}");
    assert_eq!(text, "body is required.");
    // The tracker's refusal keeps its contract wording; the tool adds nothing.
    let (text, error) = w
        .call_text(
            "orbyn_issue_comment",
            json!({ "key": "404", "body": "Looks good." }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, "issue not found");
    assert_eq!(
        w.reader.writes.lock().unwrap().len(),
        1,
        "the unknown-key attempt reached the tracker once and the blank body never"
    );
}

#[tokio::test]
async fn an_issue_state_move_answers_the_issue_and_sends_the_contract_fields() {
    let w = editable_issue_world().await;
    let (answer, error) = w
        .call_json(
            "orbyn_issue_set_state",
            json!({ "key": "1", "state": "Closed as not planned", "close_reason": "not_planned" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["key"], "1");
    assert_eq!(answer["state"]["name"], "Closed as not planned");
    assert_eq!(answer["state"]["category"], "closed");
    assert_eq!(answer["state"]["close_reason"], "not_planned");
    assert_eq!(answer["note"], ISSUE_NOTE);
    let body = answer["body"].as_str().unwrap();
    assert!(body.contains("Keep"), "{body}");
    assert!(!body.contains("ISSUE TEXT"), "{body}");
    assert_eq!(
        w.reader.writes.lock().unwrap().clone(),
        vec![json!({
            "kind": "set_state",
            "scope": "team/app",
            "key": "1",
            "state": "Closed as not planned",
            "close_reason": "not_planned",
        })],
        "the tool sends the contract's fields in the project's own scope"
    );
}

#[tokio::test]
async fn an_issue_state_move_defaults_the_reason_and_reopens_without_one() {
    let w = editable_issue_world().await;
    // A closed state with no reason is completed: the Core's contract default, not the tool's guess.
    let (answer, error) = w
        .call_json(
            "orbyn_issue_set_state",
            json!({ "key": "1", "state": "Closed" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["state"]["name"], "Closed");
    assert_eq!(answer["state"]["close_reason"], "completed");
    let (answer, error) = w
        .call_json(
            "orbyn_issue_set_state",
            json!({ "key": "1", "state": "Open" }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["state"]["name"], "Open");
    assert_eq!(
        w.reader.writes.lock().unwrap().clone(),
        vec![
            json!({
                "kind": "set_state",
                "scope": "team/app",
                "key": "1",
                "state": "Closed",
                "close_reason": "completed",
            }),
            json!({
                "kind": "set_state",
                "scope": "team/app",
                "key": "1",
                "state": "Open",
                "close_reason": null,
            }),
        ],
        "the reason the contract defaults to is the one the tracker receives"
    );
}

#[tokio::test]
async fn an_issue_state_move_refuses_arguments_the_tool_cannot_take() {
    let w = editable_issue_world().await;
    for (args, wanted) in [
        (json!({}), "key is required."),
        (json!({ "key": 1, "state": "Open" }), "key is required."),
        (json!({ "key": "1" }), "state is required."),
        (json!({ "key": "1", "state": " " }), "state is required."),
        (
            json!({ "key": "1", "state": "Open", "close_reason": 7 }),
            "close_reason must be a string.",
        ),
        (
            json!({ "key": "1", "state": "Open", "close_reason": "done" }),
            "close_reason must be completed or not_planned.",
        ),
        (
            // The route's serde enum reads the reason exactly, so a padded value is refused there
            // and here alike.
            json!({ "key": "1", "state": "Closed", "close_reason": " not_planned " }),
            "close_reason must be completed or not_planned.",
        ),
        (
            json!({ "key": "1", "state": "Done" }),
            "That state is not one this issue offers.",
        ),
        (
            json!({ "key": "1", "state": "Open", "close_reason": "completed" }),
            "A close reason is only for a closed state.",
        ),
    ] {
        let (text, error) = w.call_text("orbyn_issue_set_state", args.clone()).await;
        assert!(error, "{args} was not refused: {text}");
        assert!(text.contains(wanted), "{args}: {text}");
    }
    assert!(
        w.reader.writes.lock().unwrap().is_empty(),
        "a refused move sends no write"
    );
}

#[tokio::test]
async fn an_issue_state_move_passes_an_unsupported_edit_through_as_a_failure() {
    // The fake GitLab reader keeps its edit unbuilt: the route's 422 unsupported reaches the tool as a
    // plain failure, and nothing is read or sent.
    let w = issue_world(true).await;
    let (text, error) = w
        .call_text(
            "orbyn_issue_set_state",
            json!({ "key": "1", "state": "Open" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, "GitLab issue edits arrive in a later update.");
    assert!(w.reader.writes.lock().unwrap().is_empty());
    assert_eq!(
        w.reader.reads.load(Ordering::SeqCst),
        0,
        "nothing was read either"
    );
}

#[tokio::test]
async fn a_denied_state_move_answers_the_denial_and_runs_nothing() {
    let w = editable_issue_world().await;
    w.core
        .store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Deny,
                kind: ActionKind::Tool,
                pattern: "=orbyn_issue_set_state".into(),
                engine: None,
                note: None,
            },
            "test",
        )
        .unwrap();
    let (text, error) = w
        .call_text(
            "orbyn_issue_set_state",
            json!({ "key": "1", "state": "Closed" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(
        text,
        "Blocked by policy: Matched rule =orbyn_issue_set_state"
    );
    assert!(
        w.reader.writes.lock().unwrap().is_empty(),
        "the tracker was written"
    );
    assert_eq!(w.reader.reads.load(Ordering::SeqCst), 0, "nothing was read");
    let audit = w.core.store.list_audit(None, 100).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.action == "action.deny" && row.target == "orbyn_issue_set_state"),
        "a denied call is audited, and only as a denial"
    );
}

#[tokio::test]
async fn a_crew_worker_cannot_use_the_issue_state_tool() {
    let w = editable_issue_world().await;
    make_crew_worker(&w.core, &w.thread);
    let (text, error) = w
        .call_text(
            "orbyn_issue_set_state",
            json!({ "key": "1", "state": "Closed" }),
        )
        .await;
    assert!(error, "{text}");
    assert_eq!(text, "A crew worker cannot use orbyn_issue_set_state.");
    assert!(w.reader.writes.lock().unwrap().is_empty());
    assert_eq!(
        w.reader.reads.load(Ordering::SeqCst),
        0,
        "the refusal runs nothing"
    );
}
