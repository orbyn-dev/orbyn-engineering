//! A pull request number belongs to one repository: `?repo_id=` on a project's pull request reads names which
//! repository of the project they are about, and absent is the project's own (issue 2684).

use super::*;

/// A second repository of the project: a folder named `second-repo` (the stand-in `gh` answers its pull request
/// #12 as "Second"), with a GitHub-shaped origin so its forge is read through `gh`. Returns its repository id.
async fn add_second_repo(f: &Fixture, project: &str) -> String {
    let path = f._dir.path().join("second-repo");
    std::fs::create_dir_all(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(&path, &["config", "user.email", "t@example.com"]);
    run_git(&path, &["config", "user.name", "T"]);
    std::fs::write(path.join("a.txt"), "a\n").unwrap();
    run_git(&path, &["add", "."]);
    run_git(&path, &["commit", "-q", "-m", "first"]);
    run_git(
        &path,
        &["remote", "add", "origin", "https://github.com/o/s.git"],
    );
    let path = support::canonical(&path);
    let (status, added) = f
        .service
        .send(
            &format!("/api/projects/{project}/repos/add-folder"),
            json!({ "path": path.to_string_lossy() }),
        )
        .await;
    assert_eq!(status, 200, "{added}");
    let id = added["id"].as_str().unwrap().to_owned();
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

async fn get(f: &Fixture, path: &str) -> (u16, Value) {
    let response = f.service.get(path).send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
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
    let single = fixture().await;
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
