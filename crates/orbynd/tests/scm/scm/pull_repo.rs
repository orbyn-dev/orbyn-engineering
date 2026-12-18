//! A pull request number belongs to one repository: `?repo_id=` on a project's pull request reads names which
//! repository of the project they are about, and absent is the project's own (issue 2684).

use super::forges::{prompt_of, put_json};
use super::*;

#[path = "viewed_scope.rs"]
mod viewed_scope;
#[path = "work_items.rs"]
mod work_items;

/// A second repository of the project with the given folder name and `origin` remote. Returns its repository id.
async fn add_folder(f: &Fixture, project: &str, name: &str, remote: &str) -> String {
    let path = f._dir.path().join(name);
    std::fs::create_dir_all(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(&path, &["config", "user.email", "t@example.com"]);
    run_git(&path, &["config", "user.name", "T"]);
    std::fs::write(path.join("a.txt"), "a\n").unwrap();
    run_git(&path, &["add", "."]);
    run_git(&path, &["commit", "-q", "-m", "first"]);
    run_git(&path, &["remote", "add", "origin", remote]);
    let path = support::canonical(&path);
    let (status, added) = f
        .service
        .send(
            &format!("/api/projects/{project}/repos/add-folder"),
            json!({ "path": path.to_string_lossy() }),
        )
        .await;
    assert_eq!(status, 200, "{added}");
    added["id"].as_str().unwrap().to_owned()
}

async fn add_repo(f: &Fixture, project: &str, name: &str, remote: &str) -> String {
    let id = add_folder(f, project, name, remote).await;
    let (status, trusted) = f
        .service
        .send(
            &format!("/api/projects/{project}/repos/{id}/trust"),
            json!({}),
        )
        .await;
    assert_eq!(status, 200, "{trusted}");
    id
}

/// A second repository of the project: a folder named `second-repo` (the stand-in `gh` answers its pull request
/// #12 as "Second"), with a GitHub-shaped origin so its forge is read through `gh`. Returns its repository id.
async fn add_second_repo(f: &Fixture, project: &str) -> String {
    add_repo(f, project, "second-repo", "https://github.com/o/s.git").await
}

async fn get(f: &Fixture, path: &str) -> (u16, Value) {
    let response = f.service.get(path).send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn forge_access_and_mapping_are_bound_to_the_trusted_repository_and_origin() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    // No login is available. Choosing Forgejo should still pin the host, without claiming access.
    let gt = f._dir.path().join("bin/gt");
    std::fs::write(&gt, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&gt, std::fs::Permissions::from_mode(0o755)).unwrap();
    let project = f.project().await;
    let id = add_folder(&f, &project, "custom", "https://example.test/o/other.git").await;
    let primary = format!("/api/projects/{project}/forge-access");
    let scoped = format!("{primary}?repo_id={id}");
    let (status, original) = get(&f, &primary).await;
    assert_eq!(status, 200, "{original}");
    assert_eq!(original["forge"], "github");
    assert_eq!(original["can_map"], false);
    let wrong = json!({"origin_id": original["origin_id"], "mapping": "forgejo"});
    let (status, refused) = get(&f, &scoped).await;
    assert_eq!(status, 409, "{refused}");
    assert_eq!(refused["code"], "repo_untrusted");
    assert_eq!(put_json(&f.service, &scoped, wrong.clone()).await, 409);
    let trust = format!("/api/projects/{project}/repos/{id}/trust");
    assert_eq!(f.service.send(&trust, json!({})).await.0, 200);
    let (status, custom) = get(&f, &scoped).await;
    assert_eq!(status, 200, "{custom}");
    assert_eq!(custom["host"], "https://example.test");
    assert_eq!(custom["repository"], "o/other");
    assert_eq!(custom["can_map"], true);
    assert_eq!(custom["mapping"], "auto");
    assert_eq!(put_json(&f.service, &scoped, wrong).await, 409);
    assert_eq!(get(&f, &scoped).await.1["mapping"], "auto");
    let mapping = |value: &str| json!({"origin_id": custom["origin_id"], "mapping": value});
    assert_eq!(put_json(&f.service, &scoped, mapping("forgejo")).await, 200);
    let pinned = f.service.json(&scoped).await;
    assert_eq!(pinned["forge"], "forgejo");
    assert_eq!(pinned["mapping"], "forgejo");
    assert_eq!(pinned["readable"], false);
    assert!(pinned["problem"].is_string());
    assert_eq!(f.service.json(&primary).await["mapping"], "auto");
    assert_eq!(put_json(&f.service, &scoped, mapping("auto")).await, 200);
    assert_eq!(f.service.json(&scoped).await["mapping"], "auto");
    let unknown = format!("{primary}?repo_id=no-such-repo");
    assert_eq!(get(&f, &unknown).await.0, 404);
    assert_eq!(
        put_json(&f.service, &unknown, mapping("forgejo")).await,
        404
    );
    let ambiguous = format!("{scoped}&repo_id={project}");
    assert_eq!(put_json(&f.service, &ambiguous, mapping("auto")).await, 400);
}

#[tokio::test]
async fn repo_id_picks_the_repository_a_pull_request_number_is_read_from() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    let project = f.project().await;
    let second = add_second_repo(&f, &project).await;
    let base = format!("/api/projects/{project}/pulls/12");

    // Absent is the project's own repository, so an older link keeps opening it.
    let (code, primary) = get(&f, &base).await;
    assert_eq!(code, 200, "{primary}");
    assert_eq!(primary["pull"]["title"], "T");
    // The project's own id names the same repository.
    let (code, named) = get(&f, &format!("{base}?repo_id={project}")).await;
    assert_eq!(code, 200, "{named}");
    assert_eq!(named["pull"]["title"], "T");
    // The second repository's id reads its own pull request of the same number, and each is kept apart.
    let (code, other) = get(&f, &format!("{base}?repo_id={second}")).await;
    assert_eq!(code, 200, "{other}");
    assert_eq!(other["pull"]["title"], "Second");
    let (_, again) = get(&f, &base).await;
    assert_eq!(
        again["pull"]["title"], "T",
        "the read of one is not the other's"
    );
    // The reads the detail page makes beside it take the same scope.
    for part in [
        "checks",
        "files",
        "comments",
        "timeline",
        "breakdown",
        "revisions",
    ] {
        let (code, body) = get(&f, &format!("{base}/{part}?repo_id={second}")).await;
        assert_eq!(code, 200, "{part}: {body}");
    }
    let log = f.log();
    assert!(log.contains("pr view 12"), "{log}");
}

#[tokio::test]
async fn an_unknown_repo_id_is_a_404_and_a_project_without_one_refuses_it() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    let project = f.project().await;
    add_second_repo(&f, &project).await;
    for part in ["", "/checks", "/files", "/linked-threads"] {
        let (code, body) = get(
            &f,
            &format!("/api/projects/{project}/pulls/12{part}?repo_id=no-such-repo"),
        )
        .await;
        assert_eq!(code, 404, "{part}: {body}");
    }

    // Without multi-repository support there is no second repository to name.
    let single = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "0".to_owned())]).await;
    single.hosted();
    let project = single.project().await;
    let (code, body) = get(
        &single,
        &format!("/api/projects/{project}/pulls/12?repo_id=anything"),
    )
    .await;
    assert_eq!(code, 404, "{body}");
    let (code, body) = get(&single, &format!("/api/projects/{project}/pulls/12")).await;
    assert_eq!(code, 200, "{body}");
}

#[tokio::test]
async fn the_threads_that_link_a_pull_request_are_those_of_its_repository() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    let project = f.project().await;
    let second = add_second_repo(&f, &project).await;
    // The fixture's thread links #12 in the project's own repository.
    let (code, linked) = f
        .service
        .send(
            &format!("/api/threads/{}/pulls", f.thread),
            json!({ "number": 12 }),
        )
        .await;
    assert_eq!(code, 201, "{linked}");
    let base = format!("/api/projects/{project}/pulls/12/linked-threads");
    let (_, primary) = get(&f, &base).await;
    assert_eq!(primary.as_array().unwrap().len(), 1, "{primary}");
    let (code, other) = get(&f, &format!("{base}?repo_id={second}")).await;
    assert_eq!(code, 200, "{other}");
    assert!(other.as_array().unwrap().is_empty(), "{other}");
}

#[tokio::test]
async fn the_list_of_one_repository_is_addressable_and_an_unknown_one_is_a_404() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    let project = f.project().await;
    let second = add_second_repo(&f, &project).await;
    let base = format!("/api/projects/{project}/pulls?state=open");
    let (code, primary) = get(&f, &base).await;
    assert_eq!(code, 200, "{primary}");
    assert_eq!(primary[0]["title"], "Other");
    let (code, other) = get(&f, &format!("{base}&repo_id={second}")).await;
    assert_eq!(code, 200, "{other}");
    assert_eq!(other[0]["title"], "Other (second)");
    let (code, body) = get(&f, &format!("{base}&repo_id=no-such-repo")).await;
    assert_eq!(code, 404, "{body}");
}

#[tokio::test]
async fn details_read_the_repository_each_entry_names_and_keep_their_cache_apart() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    let project = f.project().await;
    let second = add_second_repo(&f, &project).await;
    let asked = |log: &str| {
        log.lines()
            .filter(|line| line.contains("reviewRequests"))
            .count()
    };
    let both = json!({ "pulls": [
        { "project_id": project, "number": 3, "updated_at": "t1" },
        { "project_id": project, "repo_id": second, "number": 3, "updated_at": "t1" },
    ] });
    let (code, response) = f.service.send("/api/pulls/details", both.clone()).await;
    assert_eq!(code, 200, "{response}");
    let rows = response["details"].as_array().unwrap();
    assert_eq!(
        rows.len(),
        2,
        "the same number in two repositories is two rows: {response}"
    );
    let own = rows.iter().find(|r| r.get("repo_id").is_none()).unwrap();
    let other = rows
        .iter()
        .find(|r| r["repo_id"] == second.as_str())
        .unwrap();
    assert_eq!(own["created_at"], "2026-01-02T03:04:05Z");
    assert_eq!(
        other["created_at"], "2027-01-02T03:04:05Z",
        "read in the second folder"
    );
    assert_eq!(asked(&f.log()), 2, "one read per repository");
    // Each repository's known row is reused on its own, never the other's.
    f.service.send("/api/pulls/details", both).await;
    assert_eq!(asked(&f.log()), 2);
    // Naming the project's own id is the primary repository, the same row and cache.
    let named = json!({ "pulls": [{ "project_id": project, "repo_id": project, "number": 3, "updated_at": "t1" }] });
    let (_, response) = f.service.send("/api/pulls/details", named).await;
    assert_eq!(response["details"][0]["created_at"], "2026-01-02T03:04:05Z");
    assert!(response["details"][0].get("repo_id").is_none());
    assert_eq!(asked(&f.log()), 2);
    // A repository that is not the project's leaves its rows out whole.
    let unknown =
        json!({ "pulls": [{ "project_id": project, "repo_id": "no-such-repo", "number": 3 }] });
    let (code, response) = f.service.send("/api/pulls/details", unknown).await;
    assert_eq!(code, 200, "{response}");
    assert_eq!(response["details"].as_array().unwrap().len(), 0);
}

/// A second repository whose pull request #12 can be checked out: its origin is the GitHub-shaped URL the forge
/// is read from, rewritten to a local bare remote that has the pull request's branch `feature`.
fn serve_second_repo_branch(f: &Fixture) {
    let path = support::canonical(f._dir.path().join("second-repo"));
    let bare = f._dir.path().join("second-remote.git");
    run_git(
        f._dir.path(),
        &["init", "-q", "--bare", bare.to_str().unwrap()],
    );
    run_git(&path, &["branch", "feature"]);
    run_git(&path, &["push", "-q", bare.to_str().unwrap(), "feature"]);
    run_git(
        &path,
        &[
            "config",
            &format!("url.{}.insteadOf", bare.display()),
            "https://github.com/o/s.git",
        ],
    );
}

#[tokio::test]
async fn a_second_repositorys_pull_request_has_a_review_guide_of_its_own() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    let project = f.project().await;
    let second = add_second_repo(&f, &project).await;
    let preferences = format!("/api/projects/{project}/preferences");
    let on = json!({ "values": { "review_guides_enabled": true } });
    assert_eq!(put_json(&f.service, &preferences, on).await, 200);
    let guide = format!("/api/projects/{project}/pulls/12/guide");
    let other = format!("{guide}?repo_id={second}");

    // The state is read for the second repository, not refused as off.
    let (code, state) = get(&f, &other).await;
    assert_eq!(code, 200, "{state}");
    assert_eq!(state, json!({ "enabled": true, "guide": null }));

    // Its guide thread links the second repository's pull request and tells the agent where to read it.
    let (code, thread) = f.service.send(&other, json!({ "engine": "codex" })).await;
    assert_eq!(code, 201, "{thread}");
    let id = thread["id"].as_str().unwrap().to_owned();
    let (_, primary_links) = get(&f, &format!("/api/threads/{id}/pulls")).await;
    assert!(
        primary_links.as_array().unwrap().is_empty(),
        "{primary_links}"
    );
    let (_, second_links) = get(&f, &format!("/api/threads/{id}/pulls?repo_id={second}")).await;
    assert_eq!(second_links[0]["title"], "Second", "{second_links}");
    let prompt = prompt_of(&f.service, &id).await;
    assert!(prompt.contains("second-repo"), "{prompt}");

    // The agent writes it by number; it lands on the repository its thread linked.
    f.service
        .patch(&id, json!({ "permission_mode": "full_access" }))
        .await;
    f.service.finished(&id).await;
    let run = f
        .service
        .admit(
            &id,
            r#"[mcp-call:orbyn_pull_guide_write]{"number":12,"head_sha":"abcdef1","stops":[{"title":"Second's stop","summary":"Why."}]}[/mcp-call]"#,
        )
        .await;
    let events = f
        .service
        .events_until(&id, None, |event| {
            event["event"]["type"] == "RUN_FINISHED" && event["event"]["runId"] == run
        })
        .await;
    let text = support::text_of(&events);
    assert!(text.contains("tool error=false"), "{text}");
    let (_, written) = get(&f, &other).await;
    assert_eq!(
        written["guide"]["stops"][0]["title"], "Second's stop",
        "{written}"
    );
    let (_, primary) = get(&f, &guide).await;
    assert_eq!(
        primary["guide"],
        Value::Null,
        "the primary's #12 has no guide"
    );

    // A question about a stop opens a thread with the stop as its draft.
    let (code, asked) = f
        .service
        .send(
            &format!("{guide}/ask?repo_id={second}"),
            json!({ "engine": "codex", "stop": 0 }),
        )
        .await;
    assert_eq!(code, 201, "{asked}");
    assert!(
        asked["draft"].as_str().unwrap().contains("Second's stop"),
        "{asked}"
    );
    let (code, none) = f
        .service
        .send(
            &format!("{guide}/ask"),
            json!({ "engine": "codex", "stop": 0 }),
        )
        .await;
    assert_eq!(code, 404, "the primary has no stop to ask about: {none}");
}

#[tokio::test]
async fn work_on_this_opens_a_thread_on_a_second_repositorys_pull_request() {
    let flags = ["ORBYN_MULTI_REPO", "ORBYN_CREW_PREVIEW"].map(|key| (key.into(), "1".into()));
    let f = fixture_with(flags.into()).await;
    f.hosted();
    let project = super::forges::project_with_chief(&f).await;
    let second = add_second_repo(&f, &project).await;
    serve_second_repo_branch(&f);
    let url = format!("/api/projects/{project}/pulls/12/work?repo_id={second}");
    let (code, claude) = f.service.send(&url, json!({"engine":"claude"})).await;
    assert_eq!(json!([code, claude["engine"]]), json!([201, "claude"]));
    let (code, thread) = f.service.send(&url, json!({"engine":"codex"})).await;
    assert_eq!(thread["model"], "fake-big");
    assert_eq!(thread["effort"], "xhigh");
    assert_eq!(code, 201, "{thread}");
    let id = thread["id"].as_str().unwrap();
    assert_eq!(thread["title"], "Second");
    assert!(
        thread["cwd"].as_str().unwrap().contains("second-repo"),
        "the thread works in the second repository: {thread}"
    );
    let (_, second_links) = get(&f, &format!("/api/threads/{id}/pulls?repo_id={second}")).await;
    assert_eq!(second_links[0]["title"], "Second", "{second_links}");
    let (_, primary_links) = get(&f, &format!("/api/threads/{id}/pulls")).await;
    assert!(
        primary_links.as_array().unwrap().is_empty(),
        "{primary_links}"
    );
    // The second repository's page finds them; the primary's #12 does not.
    let base = format!("/api/projects/{project}/pulls/12/linked-threads");
    let (_, found) = get(&f, &format!("{base}?repo_id={second}")).await;
    assert_eq!(found.as_array().unwrap().len(), 2, "{found}");
    let (_, primary) = get(&f, &base).await;
    assert!(primary.as_array().unwrap().is_empty(), "{primary}");
}

#[tokio::test]
async fn explorer_and_rerun_routes_scope_to_second_repo_when_repo_id_is_set() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    f.hosted();
    let project = f.project().await;
    let second = add_second_repo(&f, &project).await;
    let second_dir = f._dir.path().join("second-repo");
    std::fs::write(second_dir.join("second-only.txt"), "from second\n").unwrap();

    let (code, worktrees) = get(
        &f,
        &format!("/api/projects/{project}/worktrees?repo_id={second}"),
    )
    .await;
    assert_eq!(code, 200, "{worktrees}");
    let wt_id = worktrees["worktrees"][0]["id"].as_str().unwrap();
    let (code, file) = get(
        &f,
        &format!(
            "/api/projects/{project}/worktrees/{wt_id}/file?path=second-only.txt&repo_id={second}"
        ),
    )
    .await;
    assert_eq!(code, 200, "{file}");
    assert_eq!(file["content"], "from second\n");

    let (code, body) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/12/checks/rerun?repo_id={second}"),
            json!({ "check": "e2e" }),
        )
        .await;
    assert_eq!(code, 202, "{body}");

    let (code, log_body) = get(
        &f,
        &format!("/api/projects/{project}/pulls/12/checks/log?check=e2e&repo_id={second}"),
    )
    .await;
    assert_eq!(code, 200, "{log_body}");
    assert_eq!(log_body["check"], "e2e");
}

#[tokio::test]
async fn non_github_viewed_marks_are_kept_per_repository() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    let glab = f._dir.path().join("bin").join("glab");
    std::fs::write(
        &glab,
        r#"#!/bin/sh
printf '%s\n' "glab $*" >> "$GH_LOG"
printf '%s\n' '[{"new_path":"a.rs","old_path":"a.rs","diff":"@@ -1 +1 @@\n-x\n+y"},{"new_path":"b.rs","old_path":"b.rs","diff":"@@ -1 +1 @@\n-a\n+b"}]'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&glab, std::fs::Permissions::from_mode(0o755)).unwrap();
    run_git(
        &f.checkout,
        &["remote", "set-url", "origin", "https://gitlab.com/o/r.git"],
    );
    let project = f.project().await;
    let second = add_repo(&f, &project, "second-gitlab", "https://gitlab.com/o/s.git").await;
    let files_url = format!("/api/projects/{project}/pulls/12/files");
    let viewed_url = format!("/api/projects/{project}/pulls/12/viewed");

    // Marking in the second repository stores the mark for that repository only.
    let (code, body) = f
        .service
        .send(
            &format!("{viewed_url}?repo_id={second}"),
            json!({ "paths": ["a.rs"], "viewed": true }),
        )
        .await;
    assert_eq!(code, 204, "{body}");

    let (code, second_files) = get(&f, &format!("{files_url}?repo_id={second}")).await;
    assert_eq!(code, 200, "{second_files}");
    assert_eq!(second_files[0]["viewed"], true);
    assert_eq!(second_files[0]["viewed_synced"], false);
    assert_eq!(second_files[1]["viewed"], false);

    // Primary (omitted repo_id and explicit project id) remains unviewed.
    let (code, primary_files) = get(&f, &files_url).await;
    assert_eq!(code, 200, "{primary_files}");
    assert_eq!(primary_files[0]["viewed"], false);
    assert_eq!(primary_files[1]["viewed"], false);
    let (code, named_primary) = get(&f, &format!("{files_url}?repo_id={project}")).await;
    assert_eq!(code, 200, "{named_primary}");
    assert_eq!(named_primary[0]["viewed"], false);

    // Marking in the primary repository leaves the second repository's marks untouched.
    let (code, body) = f
        .service
        .send(&viewed_url, json!({ "paths": ["b.rs"], "viewed": true }))
        .await;
    assert_eq!(code, 204, "{body}");
    let (_, primary_after) = get(&f, &format!("{files_url}?repo_id={project}")).await;
    assert_eq!(primary_after[0]["viewed"], false);
    assert_eq!(primary_after[1]["viewed"], true);
    let (_, second_after) = get(&f, &format!("{files_url}?repo_id={second}")).await;
    assert_eq!(second_after[0]["viewed"], true);
    assert_eq!(second_after[1]["viewed"], false);

    // Unmarking in the second repository clears only its own mark.
    let (code, _) = f
        .service
        .send(
            &format!("{viewed_url}?repo_id={second}"),
            json!({ "paths": ["a.rs"], "viewed": false }),
        )
        .await;
    assert_eq!(code, 204);
    let (_, second_cleared) = get(&f, &format!("{files_url}?repo_id={second}")).await;
    assert_eq!(second_cleared[0]["viewed"], false);
    let (_, primary_kept) = get(&f, &files_url).await;
    assert_eq!(primary_kept[1]["viewed"], true);

    // Unknown repo_id is 404 on viewed, and when multi_repo is off any foreign repo_id is 404.
    let (code, _) = f
        .service
        .send(
            &format!("{viewed_url}?repo_id=no-such-repo"),
            json!({ "paths": ["a.rs"], "viewed": true }),
        )
        .await;
    assert_eq!(code, 404);
    let single = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "0".to_owned())]).await;
    let single_project = single.project().await;
    let (code, _) = single
        .service
        .send(
            &format!("/api/projects/{single_project}/pulls/12/viewed?repo_id=anything"),
            json!({ "paths": ["a.rs"], "viewed": true }),
        )
        .await;
    assert_eq!(code, 404);
}

#[tokio::test]
async fn linked_publish_requires_trust_an_explicit_provider_and_no_origin() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    let project = f.project().await;
    let id = add_folder(
        &f,
        &project,
        "linked-publish",
        "https://example.test/o/linked.git",
    )
    .await;
    let url = format!("/api/projects/{project}/repos/{id}");
    let publish = format!("{url}/publish");
    let request = json!({"forge":"forgejo","private":true,"host_url":"https://example.test","owner":"ada","expected_branch":"main"});
    let (status, body) = f.service.send(&publish, request.clone()).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "repo_untrusted");
    assert_eq!(
        f.service.send(&format!("{url}/trust"), json!({})).await.0,
        200
    );
    let legacy = json!({"name":"ada/other","visibility":"private"});
    assert_eq!(f.service.send(&publish, legacy).await.0, 400);
    let mut missing_branch = request.clone();
    missing_branch
        .as_object_mut()
        .unwrap()
        .remove("expected_branch");
    assert_eq!(f.service.send(&publish, missing_branch).await.0, 400);
    assert_eq!(
        f.service
            .send(&publish, json!({"private":true,"expected_branch":"main"}))
            .await
            .0,
        422
    );
    let (status, body) = f.service.send(&publish, request.clone()).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "invalid_input");
    assert_eq!(
        f.service
            .send(
                &format!("/api/projects/{project}/repos/{project}/publish"),
                request
            )
            .await
            .0,
        404
    );
}
