use super::*;

#[tokio::test]
async fn forges_report_each_cli_and_bitbucket_says_why_not() {
    let f = fixture().await;
    let forges = f.service.json("/api/forges").await;
    let github = forges
        .as_array()
        .unwrap()
        .iter()
        .find(|forge| forge["id"] == "github")
        .unwrap();
    assert_eq!(github["installed"], true);
    assert_eq!(github["signed_in"], true);
    assert_eq!(github["enabled"], true);
    assert_eq!(github["accounts"][0], "octo");
    assert_eq!(github["viewer"], "me");
    let bitbucket = forges
        .as_array()
        .unwrap()
        .iter()
        .find(|forge| forge["id"] == "bitbucket")
        .unwrap();
    assert!(bitbucket["program"].is_null());
    assert!(bitbucket["problem"].as_str().unwrap().contains("tokens"));
    // Turning a host off is a setting; the list still carries its real CLI state.
    let off = json!({ "values": { "disabled_source_control_hosts": ["github"] } });
    assert_eq!(put_json(&f.service, "/api/preferences", off).await, 200);
    let forges = f.service.json("/api/forges").await;
    let github = forges
        .as_array()
        .unwrap()
        .iter()
        .find(|forge| forge["id"] == "github")
        .unwrap();
    assert_eq!(github["enabled"], false);
    assert_eq!(github["signed_in"], true);
    f.hosted();
    run_git(
        &f.checkout,
        &["remote", "set-url", "origin", "git@bitbucket.org:o/r.git"],
    );
    let project = f.project().await;
    let response = f
        .service
        .get(&format!("/api/projects/{project}/pulls"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 422);
}

/// Stand-ins for the other CLIs: each logs its arguments and prints one record in
/// that tool's own JSON. They prove the routing and parsing, not the real flags.
const OTHER_CLIS: &[(&str, &str, &str)] = &[
    (
        "glab",
        "https://gitlab.com/o/r.git",
        r#"[{"iid":5,"title":"Lab","web_url":"u","state":"opened","source_branch":"h","target_branch":"main","author":{"username":"a"}}]"#,
    ),
    (
        "az",
        "https://dev.azure.com/o/p/_git/r",
        r#"[{"pullRequestId":5,"title":"Lab","status":"active","sourceRefName":"refs/heads/h","targetRefName":"refs/heads/main","createdBy":{"displayName":"a"}}]"#,
    ),
    (
        "tea",
        "https://codeberg.org/o/r.git",
        r#"[{"index":5,"title":"Lab","state":"open","head":"h","base":"main","poster":"a"}]"#,
    ),
];

#[tokio::test]
async fn gitlab_azure_and_forgejo_list_and_merge_through_their_own_clis() {
    let f = fixture().await;
    let dir = f
        .checkout
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let project = f.project().await;
    for (program, remote, reply) in OTHER_CLIS {
        let script = format!("#!/bin/sh\necho \"{program} $@\" >> \"$GH_LOG\"\necho '{reply}'\n");
        let path = dir.join("bin").join(program);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        run_git(&f.checkout, &["remote", "set-url", "origin", remote]);
        let pulls = f
            .service
            .json(&format!("/api/projects/{project}/pulls"))
            .await;
        assert_eq!(pulls[0]["number"], 5, "{program}: {pulls}");
        assert_eq!(pulls[0]["state"], "open", "{program}");
        assert_eq!(pulls[0]["head"], "h", "{program}");
        assert_eq!(pulls[0]["author"], "a", "{program}");
        let (code, body) = f
            .service
            .send(
                &format!("/api/projects/{project}/pulls/5/merge"),
                json!({ "method": "squash", "delete_branch": true }),
            )
            .await;
        assert_eq!(code, 202, "{program}: {body}");
    }
    let log = f.log();
    for expected in [
        "glab mr merge 5 --yes --squash --remove-source-branch",
        "az repos pr update --id 5 --detect true --status completed --squash true",
        "tea pulls merge --style squash 5",
    ] {
        assert!(log.contains(expected), "missing {expected}\n{log}");
    }
    // A forge with no route for this says so instead of guessing.
    let (code, body) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/5/comments"),
            json!({ "body": "hi" }),
        )
        .await;
    assert_eq!((code, body["code"].as_str()), (422, Some("unsupported")));
}

/// Stand-ins that answer the head read with a sha from a file beside them, or fail when told to.
/// `read` is the part of the command that asks for the pull request.
const HEAD_CLIS: &[(&str, &str, &str, &str)] = &[
    (
        "glab",
        "https://gitlab.com/o/r.git",
        "mr view",
        r#"{"iid":5,"sha":"HEAD"}"#,
    ),
    (
        "az",
        "https://dev.azure.com/o/p/_git/r",
        "repos pr show",
        r#"{"pullRequestId":5,"lastMergeSourceCommit":{"commitId":"HEAD"}}"#,
    ),
    (
        "tea",
        "https://codeberg.org/o/r.git",
        "api repos",
        r#"{"head":{"sha":"HEAD"}}"#,
    ),
];

#[tokio::test]
async fn forges_without_a_head_flag_read_the_head_before_they_merge() {
    let f = fixture().await;
    let dir = f
        .checkout
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let bin = dir.join("bin");
    let project = f.project().await;
    for (program, remote, read, reply) in HEAD_CLIS {
        let script = format!(
            "#!/bin/sh\necho \"{program} $@\" >> \"$GH_LOG\"\ncase \"$*\" in\n  *'{read}'*) [ -f \"{dir}/unreadable\" ] && {{ echo boom >&2; exit 1; }}\n    echo '{reply}' | sed \"s/HEAD/$(cat {dir}/head)/\" ;;\nesac\n",
            dir = bin.display()
        );
        let path = bin.join(program);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        run_git(&f.checkout, &["remote", "set-url", "origin", remote]);
        let merge = |expected: Option<&str>| {
            let mut body =
                json!({ "method": if *program == "glab" { "rebase" } else { "squash" } });
            if let Some(head) = expected {
                body["expected_head"] = json!(head);
            }
            let service = &f.service;
            let url = format!("/api/projects/{project}/pulls/5/merge");
            async move { service.send(&url, body).await }
        };
        let merged = |log: &str| {
            log.lines()
                .filter(|line| line.contains("merge") || line.contains("update --id"))
                .count()
        };
        let _ = std::fs::remove_file(bin.join("unreadable"));
        std::fs::write(bin.join("head"), "aaa").unwrap();

        // A match merges, after one read of the head.
        let before = merged(&f.log());
        let (code, body) = merge(Some("aaa")).await;
        assert_eq!(code, 202, "{program}: {body}");
        assert_eq!(merged(&f.log()), before + 1, "{program}");
        assert!(f.log().contains(read), "{program} read the head first");

        // A head that moved refuses with its own code and merges nothing.
        std::fs::write(bin.join("head"), "bbb").unwrap();
        let before = merged(&f.log());
        let (code, body) = merge(Some("aaa")).await;
        assert_eq!(
            (code, body["code"].as_str()),
            (409, Some("pull_head_changed")),
            "{program}: {body}"
        );
        assert_eq!(merged(&f.log()), before, "{program}");

        // A head that cannot be read fails closed.
        std::fs::write(bin.join("unreadable"), "").unwrap();
        let (code, body) = merge(Some("aaa")).await;
        assert_ne!(code, 202, "{program}: {body}");
        assert!(
            body["message"]
                .as_str()
                .unwrap_or("")
                .contains("not merged"),
            "{program}: {body}"
        );
        assert_eq!(merged(&f.log()), before, "{program}");

        // With no expected head there is nothing to compare, so no read and the merge goes ahead.
        std::fs::write(bin.join("head"), "ccc").unwrap();
        let _ = std::fs::remove_file(bin.join("unreadable"));
        let reads = f.log().matches(read).count();
        let (code, _) = merge(None).await;
        assert_eq!(code, 202, "{program}");
        assert_eq!(
            f.log().matches(read).count(),
            reads,
            "{program} read nothing"
        );
    }
}

#[tokio::test]
async fn github_and_a_gitlab_merge_that_is_not_a_rebase_leave_the_head_check_to_the_forge() {
    let f = fixture().await;
    let dir = f
        .checkout
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let project = f.project().await;
    // GitHub: the flag goes with the merge, and the head is not read first.
    f.hosted();
    let before = f.log().matches("pr view").count();
    let (code, _) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/12/merge"),
            json!({ "method": "squash", "expected_head": "abc" }),
        )
        .await;
    assert_eq!(code, 202);
    let log = f.log();
    assert!(
        log.contains("pr merge 12 --squash --match-head-commit abc"),
        "{log}"
    );
    assert_eq!(log.matches("pr view").count(), before, "{log}");
    // GitLab squash: the flag goes with the merge, and nothing is read first.
    let script = "#!/bin/sh\necho \"glab $@\" >> \"$GH_LOG\"\n";
    let path = dir.join("bin").join("glab");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    run_git(
        &f.checkout,
        &["remote", "set-url", "origin", "https://gitlab.com/o/r.git"],
    );
    let (code, _) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/5/merge"),
            json!({ "method": "squash", "expected_head": "abc" }),
        )
        .await;
    assert_eq!(code, 202);
    let log = f.log();
    assert!(
        log.contains("glab mr merge 5 --yes --squash --sha abc"),
        "{log}"
    );
    assert!(!log.contains("mr view"), "{log}");
}

/// The first message a thread was sent, as its prompt events carry it.
pub(super) async fn prompt_of(service: &Service, thread: &str) -> String {
    service.finished(thread).await;
    service
        .all_events(thread)
        .await
        .iter()
        .filter(|event| event["event"]["type"] == "TEXT_MESSAGE_CONTENT")
        .filter(|event| {
            event["event"]["messageId"]
                .as_str()
                .unwrap_or_default()
                .ends_with(":prompt")
        })
        .filter_map(|event| event["event"]["delta"].as_str())
        .collect()
}

pub(super) async fn put_json(service: &Service, path: &str, body: Value) -> u16 {
    service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test]
async fn a_review_guide_is_written_by_a_linked_thread_that_reads_the_pull_request() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let guide = format!("/api/projects/{project}/pulls/12/guide");
    let state = f.service.json(&guide).await;
    assert_eq!(state, json!({ "enabled": false, "guide": null }));
    let (code, refused) = f.service.send(&guide, json!({ "engine": "codex" })).await;
    assert!((400..500).contains(&code), "{refused}");
    assert!(refused.to_string().contains("Review guides are off"));

    let preferences = format!("/api/projects/{project}/preferences");
    let on = json!({ "values": {
        "review_guides_enabled": true,
        "review_guide_instructions": "Lead with the migration.",
        "review_guide_model": "guide-model",
    } });
    assert_eq!(put_json(&f.service, &preferences, on).await, 200);
    assert_eq!(f.service.json(&guide).await["enabled"], true);
    let (code, thread) = f.service.send(&guide, json!({ "engine": "codex" })).await;
    assert_eq!(code, 201, "{thread}");
    let id = thread["id"].as_str().unwrap();
    assert_eq!(thread["title"], "Review guide for #12");
    assert_eq!(thread["project_id"], project.as_str());
    assert!(thread["worktree"].is_null());
    let linked = f.service.json(&format!("/api/threads/{id}/pulls")).await;
    assert_eq!(linked[0]["number"], 12);
    let prompt = prompt_of(&f.service, id).await;
    assert!(
        prompt.contains("pull request #12, \"T\" at commit abc"),
        "{prompt}"
    );
    assert!(prompt.contains("with `gh`"), "{prompt}");
    assert!(prompt.contains("`orbyn_pull_guide_write` once with number 12, head_sha \"abc\""));
    assert!(
        !f.log().contains("pr comment"),
        "reading writes nothing to the forge"
    );
}
