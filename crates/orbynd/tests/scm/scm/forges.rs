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

// Azure resolves the two GUIDs, compares the exact REST route with the CLI
// read, sends one pinned PATCH, then reads the outcome back before succeeding.
pub(super) const AZURE_LIFECYCLE: &str = r#"
case "$*" in
  *"--resource repositories"*)
    echo '{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","name":"r","project":{"id":"11111111-2222-3333-4444-555555555555","name":"p"}}'
    exit 0 ;;
  "repos pr show "*|*"--resource pullRequests "*)
    dir=$(dirname "$0")
    [ -f "$dir/unreadable" ] && { echo boom >&2; exit 1; }
    head=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
    if [ -f "$dir/head" ]; then head=$(cat "$dir/head"); fi
    status=active
    if [ -f "$dir/completed" ]; then status=completed; rm "$dir/completed"; fi
    case "$*" in
      *"--http-method PATCH"*) touch "$dir/completed"; status=completed ;;
    esac
    echo '{"pullRequestId":5,"lastMergeSourceCommit":{"commitId":"HEAD"},"lastMergeTargetCommit":{"commitId":"cccccccccccccccccccccccccccccccccccccccc"},"lastMergeCommit":{"commitId":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"},"repository":{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","project":{"id":"11111111-2222-3333-4444-555555555555"}},"status":"STATE","sourceRefName":"refs/heads/h","targetRefName":"refs/heads/main"}' | sed "s/HEAD/$head/;s/STATE/$status/"
    exit 0 ;;
esac
"#;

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
        r#"[{"pullRequestId":5,"title":"Lab","status":"active","sourceRefName":"refs/heads/h","targetRefName":"refs/heads/main","createdBy":{"displayName":"a"},"repository":{"id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","project":{"id":"11111111-2222-3333-4444-555555555555"}}}]"#,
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
        let lifecycle = if *program == "az" {
            AZURE_LIFECYCLE
        } else {
            ""
        };
        let script = format!(
            "#!/bin/sh\necho \"{program} $@\" >> \"$GH_LOG\"\n{lifecycle}\necho '{reply}'\n"
        );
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
        let url = format!("/api/projects/{project}/pulls/5/merge");
        let mut options = json!({ "method": "squash" });
        if *program == "tea" {
            // A separate pre-read cannot pin a tea merge. No unsupported option
            // may be dropped to make the request succeed through the legacy CLI.
            for (key, value) in [
                (
                    "expected_head",
                    json!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
                ),
                ("delete_branch", json!(true)),
                ("auto", json!(true)),
                ("subject", json!("Subject")),
                ("body", json!("Body")),
                ("strip_credits", json!(true)),
                ("remove_agent_credits", json!(true)),
            ] {
                let mut guarded = options.clone();
                guarded[key] = value;
                let (code, body) = f.service.send(&url, guarded).await;
                assert_eq!(
                    (code, body["code"].as_str()),
                    (422, Some("unsupported")),
                    "tea {key}: {body}"
                );
                assert!(
                    !f.log().contains("tea pulls merge"),
                    "tea mutated for {key}"
                );
            }
        } else {
            options["delete_branch"] = json!(true);
        }
        let (code, body) = f.service.send(&url, options).await;
        assert_eq!(code, 202, "{program}: {body}");
    }
    let log = f.log();
    for expected in [
        "az devops invoke --area git --resource repositories --organization https://dev.azure.com/o",
        "--project 11111111-2222-3333-4444-555555555555 --repository aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
        "glab mr merge 5 --yes --squash --remove-source-branch",
        "az devops invoke --area git --resource pullRequests --organization https://dev.azure.com/o",
        "--http-method PATCH",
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
        "", // handled by AZURE_LIFECYCLE
    ),
];

#[tokio::test]
async fn gitlab_rebase_and_azure_read_the_head_before_they_merge() {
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
        let lifecycle = if *program == "az" {
            AZURE_LIFECYCLE
        } else {
            ""
        };
        let script = format!(
            "#!/bin/sh\necho \"{program} $@\" >> \"$GH_LOG\"\n{lifecycle}\ncase \"$*\" in\n  *'{read}'*) [ -f \"{dir}/unreadable\" ] && {{ echo boom >&2; exit 1; }}\n    echo '{reply}' | sed \"s/HEAD/$(cat {dir}/head)/\" ;;\nesac\n",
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
                .filter(|line| line.contains("merge") || line.contains("--http-method PATCH"))
                .count()
        };
        let _ = std::fs::remove_file(bin.join("unreadable"));
        std::fs::write(bin.join("head"), "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();

        // A match merges once, with a separate readback for Azure.
        let before = merged(&f.log());
        let (code, body) = merge(Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).await;
        assert_eq!(code, 202, "{program}: {body}");
        assert_eq!(merged(&f.log()), before + 1, "{program}");
        assert!(f.log().contains(read), "{program} read the head first");

        // A head that moved refuses with its own code and merges nothing.
        std::fs::write(bin.join("head"), "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
        let before = merged(&f.log());
        let (code, body) = merge(Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).await;
        assert_eq!(
            (code, body["code"].as_str()),
            (409, Some("pull_head_changed")),
            "{program}: {body}"
        );
        assert_eq!(merged(&f.log()), before, "{program}");

        // A head that cannot be read fails closed.
        std::fs::write(bin.join("unreadable"), "").unwrap();
        let (code, body) = merge(Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).await;
        assert_ne!(code, 202, "{program}: {body}");
        assert!(
            body["message"]
                .as_str()
                .unwrap_or("")
                .contains("not merged"),
            "{program}: {body}"
        );
        assert_eq!(merged(&f.log()), before, "{program}");

        // Azure always obtains a source commit for the pinned PATCH and checks the result.
        // GitLab rebase skips the pre-read without an expected head.
        std::fs::write(bin.join("head"), "cccccccccccccccccccccccccccccccccccccccc").unwrap();
        let _ = std::fs::remove_file(bin.join("unreadable"));
        let reads = f.log().matches(read).count();
        let (code, _) = merge(None).await;
        assert_eq!(code, 202, "{program}");
        assert_eq!(
            f.log().matches(read).count(),
            reads + if *program == "az" { 2 } else { 0 },
            "{program} head reads"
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
    let mut request = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token);
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    request.json(&body).send().await.unwrap().status().as_u16()
}

pub(super) async fn project_with_chief(f: &Fixture) -> String {
    let project = f.project().await;
    f.service.json("/api/engines/codex/models").await;
    let bot = |id: &str, name: &str, role: &str| {
        json!({
            "id":id, "name": name, "role":role, "provider":"codex",
            "model":"fake-big", "effort":"xhigh", "enabled":true,
            "face_shape":"squircle", "face_color":"#4F8EF7", "worktree_isolated":false
        })
    };
    let profile = json!({
        "project_id":project,"state":"ready","stale_reasons":[],
        "default_thread_mode":"solo", "max_parallel_bots":4,
        "roster":[bot("chief","Chief of Staff","architect"),bot("builder","Builder","builder")],
        "turn_budget":20,"cleanup_worktrees":true,"max_depth":1,"checks":[],"detected_stack":[]
    });
    let url = format!("/api/crew/projects/{project}/profile");
    assert_eq!(put_json(&f.service, &url, profile).await, 200);
    project
}

#[tokio::test]
async fn a_review_guide_is_written_by_a_linked_thread_that_reads_the_pull_request() {
    let f = fixture_with(vec![("ORBYN_CREW_PREVIEW".into(), "1".into())]).await;
    f.hosted();
    let project = project_with_chief(&f).await;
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
    assert_eq!(thread["model"], "guide-model");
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

#[tokio::test]
async fn pinned_checks_reject_a_new_head_even_for_cached_green_or_empty_results() {
    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let f = fixture().await;
    let bin = f.checkout.ancestors().nth(3).unwrap().join("bin");
    let path = bin.join("az");
    let checks = r#"
case "$*" in
  *"--resource pullRequestIterations"*)
    echo '{"value":[{"id":2,"sourceRefCommit":{"commitId":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}]}' ;;
  *"--resource pullRequestStatuses"*)
    if [ -f "$(dirname "$0")/empty" ]; then
      echo '{"value":[]}'
    else
      echo '{"value":[{"id":1,"iterationId":2,"context":{"name":"build"},"state":"succeeded"}]}'
    fi ;;
  *"--resource evaluations"*) echo '{"value":[]}' ;;
  *) exit 1 ;;
esac
"#;
    std::fs::write(&path, format!("#!/bin/sh\n{AZURE_LIFECYCLE}\n{checks}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(bin.join("head"), B).unwrap();
    run_git(
        &f.checkout,
        &[
            "remote",
            "set-url",
            "origin",
            "https://dev.azure.com/o/p/_git/r",
        ],
    );
    let project = f.project().await;
    let route = format!("/api/projects/{project}/pulls/5/checks");
    assert_eq!(f.service.json(&route).await[0]["state"], "pass");
    for empty in [false, true] {
        if empty {
            std::fs::write(bin.join("empty"), "").unwrap();
        }
        let current = f.service.json(&format!("{route}?expected_head={B}")).await;
        assert_eq!(current.as_array().unwrap().is_empty(), empty);
        for refresh in ["", "&refresh=1"] {
            let response = f
                .service
                .get(&format!("{route}?expected_head={A}{refresh}"))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 409);
            assert_eq!(
                response.json::<Value>().await.unwrap()["code"],
                "pull_head_changed"
            );
        }
    }
}
