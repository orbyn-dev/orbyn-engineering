//! The pull request people, labels and commits routes through the real service and the stand-in
//! `gh`: the reads that had a real-browser run but no route test of their own.

use super::*;

fn asked(log: &str, needle: &str) -> usize {
    log.lines().filter(|line| line.contains(needle)).count()
}

#[tokio::test]
async fn reviewer_and_label_candidates_read_the_forge_once_and_again_on_refresh() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let reviewers = format!("/api/projects/{project}/pulls/reviewers");
    let labels = format!("/api/projects/{project}/pulls/labels");

    let people = f.service.json(&reviewers).await;
    assert_eq!(people[0]["name"], "sam");
    assert_eq!(people[0]["description"], "Sam Lee");
    assert_eq!(people[1]["name"], "kim");
    assert!(people[1]["description"].is_null(), "{people}");
    let tags = f.service.json(&labels).await;
    assert_eq!(tags[0]["name"], "bug");
    assert_eq!(tags[0]["description"], "Broken");
    assert_eq!(asked(&f.log(), "assignees"), 1);
    assert_eq!(asked(&f.log(), "label list"), 1);

    // Inside its fresh time a second read comes from memory; `refresh=1` asks the forge again.
    f.service.json(&reviewers).await;
    f.service.json(&labels).await;
    assert_eq!(asked(&f.log(), "assignees"), 1, "{}", f.log());
    assert_eq!(asked(&f.log(), "label list"), 1, "{}", f.log());
    f.service.json(&format!("{reviewers}?refresh=1")).await;
    f.service.json(&format!("{labels}?refresh=true")).await;
    assert_eq!(asked(&f.log(), "assignees"), 2, "{}", f.log());
    assert_eq!(asked(&f.log(), "label list"), 2, "{}", f.log());
}

#[tokio::test]
async fn candidates_for_an_unknown_project_are_not_found() {
    let f = fixture().await;
    f.hosted();
    for path in ["pulls/reviewers", "pulls/labels", "pulls/12/revisions"] {
        let reply = f
            .service
            .get(&format!("/api/projects/nope/{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 404, "{path}");
    }
}

#[tokio::test]
async fn revisions_list_the_commits_oldest_first_and_a_commit_lists_its_files() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let revisions = f
        .service
        .json(&format!("/api/projects/{project}/pulls/12/revisions"))
        .await;
    let rows = revisions.as_array().unwrap();
    assert_eq!(rows.len(), 2, "{revisions}");
    assert_eq!(rows[0]["sha"], "aaa111");
    assert_eq!(rows[0]["message"], "First change");
    assert_eq!(
        rows[0]["author"], "sam",
        "the login wins over the commit name"
    );
    assert_eq!(rows[0]["committed_at"], "2026-01-02T03:04:05Z");
    assert_eq!(rows[1]["sha"], "bbb222");
    assert_eq!(
        rows[1]["author"], "Kim",
        "no login falls back to the commit name"
    );

    let files = f
        .service
        .json(&format!("/api/projects/{project}/commits/aaa111/files"))
        .await;
    let files = files.as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["path"], "a.rs");
    assert_eq!(files[0]["status"], "modified");
    assert_eq!(files[0]["additions"], 2);
    assert_eq!(files[0]["patch"], "@@ -1 +1,2 @@");
    assert_eq!(files[1]["path"], "c.rs");
    assert_eq!(files[1]["status"], "added");
    assert_eq!(
        files[1]["viewed"], false,
        "viewed marks belong to the pull request"
    );
    assert!(
        f.log().contains("repos/{owner}/{repo}/commits/aaa111"),
        "{}",
        f.log()
    );
}

#[tokio::test]
async fn a_commit_that_is_not_a_hash_is_refused_before_the_forge_is_asked() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let reply = f
        .service
        .get(&format!("/api/projects/{project}/commits/not-a-hash/files"))
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 400);
    assert_eq!(asked(&f.log(), "/commits/"), 0, "{}", f.log());
}
