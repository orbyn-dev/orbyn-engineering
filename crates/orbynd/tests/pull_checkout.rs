//! Pull request checkout and "work on it" through the real service: the forge is a stand-in `gh`,
//! the remote is a local bare repository that serves the pull request's head ref, and every
//! checkout, worktree and branch is real Git.

// Unix only: the stand-in `gh` is a POSIX shell script. A Windows twin needs a `.cmd`/Node
// fixture and a Windows runner to prove it, so none is claimed here.
#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup};

/// Answers `pr view` for pull request 12 (branch `feature`, base `main`) and refuses 99999. The
/// forge's latest commit is whatever `$GH_HEAD` holds, so a case chooses whether it matches.
const GH: &str = r#"#!/bin/sh
echo "$@" >> "$GH_LOG"
case "$1 $2" in
  "pr view") [ "$3" = 99999 ] && { echo "GraphQL: Could not resolve to a PullRequest with the number of 99999. (repository.pullRequest)" >&2; exit 1; }
    head=$(cat "$GH_HEAD" 2>/dev/null || echo abc)
    title=$(case "$PWD" in *second-repo*) echo "Second feature";; *) echo "Feature work";; esac)
    echo "{\"number\":$3,\"title\":\"$title\",\"url\":\"https://github.com/o/r/pull/$3\",\"state\":\"OPEN\",\"headRefName\":\"feature\",\"baseRefName\":\"main\",\"author\":{\"login\":\"me\"},\"isDraft\":false,\"labels\":[],\"reviewDecision\":\"\",\"statusCheckRollup\":[],\"body\":\"\",\"comments\":[],\"reviews\":[],\"mergeable\":\"MERGEABLE\",\"headRefOid\":\"$head\",\"baseRefOid\":\"def\",\"additions\":1,\"reviewRequests\":[]}" ;;
  "pr checks") echo '[]' ;;
  "auth status") echo "  Logged in to github.com account octo (keyring)" >&2 ;;
  "--version "*) echo "gh version 2.0" ;;
esac
"#;

struct Fixture {
    // Fields drop in declaration order: the service stops before its folder is removed.
    service: Service,
    _dir: TempDir,
    thread: String,
    checkout: PathBuf,
    gh_log: PathBuf,
    gh_head: PathBuf,
    /// The commit the pull request's head ref points at on the remote.
    feature_sha: String,
}

fn git_out(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

async fn fixture() -> Fixture {
    fixture_with(Vec::new()).await
}

async fn fixture_with(more_env: Vec<(String, String)>) -> Fixture {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    std::fs::write(&gh, GH).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let gh_log = dir.path().join("gh-log");
    let gh_head = dir.path().join("gh-head");
    let mut env = vec![
        (
            "PATH".to_owned(),
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        ),
        ("GH_LOG".to_owned(), gh_log.to_string_lossy().into_owned()),
        ("GH_HEAD".to_owned(), gh_head.to_string_lossy().into_owned()),
    ];
    env.extend(more_env);
    let (service, thread) = setup(
        &dir,
        Options {
            env,
            ..Options::default()
        },
        "codex",
    )
    .await;
    let checkout = dir.path().join("library/repo/project");
    run_git(&checkout, &["config", "user.email", "t@example.com"]);
    run_git(&checkout, &["config", "user.name", "T"]);
    std::fs::write(checkout.join("base.txt"), "base\n").unwrap();
    run_git(&checkout, &["add", "."]);
    run_git(&checkout, &["commit", "-q", "-m", "first"]);
    let remote = dir.path().join("remote.git");
    run_git(
        dir.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    run_git(
        &checkout,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    // The pull request's head: a commit on a branch the local checkout does not keep, served by
    // the remote as `refs/pull/12/head` the way a forge serves it.
    run_git(&checkout, &["switch", "-q", "-c", "feature"]);
    std::fs::write(checkout.join("feature.txt"), "feature\n").unwrap();
    run_git(&checkout, &["add", "."]);
    run_git(&checkout, &["commit", "-q", "-m", "feature work"]);
    let feature_sha = git_out(&checkout, &["rev-parse", "HEAD"]);
    run_git(
        &checkout,
        &["push", "-q", "origin", "HEAD:refs/pull/12/head"],
    );
    run_git(&checkout, &["switch", "-q", "main"]);
    run_git(&checkout, &["branch", "-q", "-D", "feature"]);
    // Forge routes need a GitHub-shaped origin; the fetch still reaches the local remote.
    run_git(
        &checkout,
        &["remote", "set-url", "origin", "https://github.com/o/r.git"],
    );
    let rewrite = format!("url.{}.insteadOf", remote.display());
    run_git(
        &checkout,
        &["config", &rewrite, "https://github.com/o/r.git"],
    );
    Fixture {
        service,
        _dir: dir,
        thread,
        checkout,
        gh_log,
        gh_head,
        feature_sha,
    }
}

impl Fixture {
    async fn project(&self) -> String {
        let thread = self
            .service
            .json(&format!("/api/threads/{}", self.thread))
            .await;
        thread["project_id"].as_str().unwrap().to_owned()
    }

    async fn checkout_pull(&self, number: u64, worktree: bool) -> (u16, Value) {
        let project = self.project().await;
        self.service
            .send(
                &format!("/api/projects/{project}/pulls/{number}/checkout"),
                json!({ "worktree": worktree }),
            )
            .await
    }

    /// A second repository of the project, like the first: a folder named `second-repo` with a commit, a local
    /// bare remote serving its pull request 12 head, and a GitHub-shaped origin the fetch is rewritten from.
    /// Added to the project and trusted. Returns its repository id and the commit the pull request's head is.
    async fn add_second_repo(&self, project: &str) -> (String, String) {
        let dir = self._dir.path();
        let path = dir.join("second-repo");
        std::fs::create_dir_all(&path).unwrap();
        run_git(&path, &["init", "-q", "-b", "main"]);
        run_git(&path, &["config", "user.email", "t@example.com"]);
        run_git(&path, &["config", "user.name", "T"]);
        std::fs::write(path.join("base.txt"), "second\n").unwrap();
        run_git(&path, &["add", "."]);
        run_git(&path, &["commit", "-q", "-m", "first"]);
        let remote = dir.join("second-remote.git");
        run_git(dir, &["init", "-q", "--bare", remote.to_str().unwrap()]);
        run_git(
            &path,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        run_git(&path, &["switch", "-q", "-c", "feature"]);
        std::fs::write(path.join("second-feature.txt"), "feature\n").unwrap();
        run_git(&path, &["add", "."]);
        run_git(&path, &["commit", "-q", "-m", "second feature work"]);
        let sha = git_out(&path, &["rev-parse", "HEAD"]);
        run_git(&path, &["push", "-q", "origin", "HEAD:refs/pull/12/head"]);
        run_git(&path, &["switch", "-q", "main"]);
        run_git(&path, &["branch", "-q", "-D", "feature"]);
        run_git(
            &path,
            &["remote", "set-url", "origin", "https://github.com/o/s.git"],
        );
        let rewrite = format!("url.{}.insteadOf", remote.display());
        run_git(&path, &["config", &rewrite, "https://github.com/o/s.git"]);
        let path = support::canonical(&path);
        let (code, added) = self
            .service
            .send(
                &format!("/api/projects/{project}/repos/add-folder"),
                json!({ "path": path.to_string_lossy() }),
            )
            .await;
        assert_eq!(code, 200, "{added}");
        let id = added["id"].as_str().unwrap().to_owned();
        let (code, trusted) = self
            .service
            .send(
                &format!("/api/projects/{project}/repos/{id}/trust"),
                json!({}),
            )
            .await;
        assert_eq!(code, 200, "{trusted}");
        (id, sha)
    }

    fn branch_list(&self) -> String {
        git_out(&self.checkout, &["branch", "--format=%(refname:short)"])
    }
}

#[tokio::test]
async fn a_worktree_checkout_adds_the_pull_request_branch_and_leaves_the_project_alone() {
    let f = fixture().await;
    std::fs::write(&f.gh_head, &f.feature_sha).unwrap();
    let (code, body) = f.checkout_pull(12, true).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["branch"], "feature");
    assert_eq!(
        body["warning"],
        Value::Null,
        "the head is the forge's latest"
    );
    let path = PathBuf::from(body["path"].as_str().unwrap());
    assert_eq!(path.file_name().unwrap(), "pr-12");
    assert!(
        path.parent().unwrap().to_string_lossy().ends_with("-wt"),
        "a sibling worktree root: {}",
        path.display()
    );
    assert_eq!(git_out(&path, &["rev-parse", "HEAD"]), f.feature_sha);
    assert_eq!(git_out(&path, &["branch", "--show-current"]), "feature");
    assert!(path.join("feature.txt").is_file());
    // The project's own checkout stays where it was.
    assert_eq!(git_out(&f.checkout, &["branch", "--show-current"]), "main");
    assert!(!f.checkout.join("feature.txt").exists());
    let listed = git_out(&f.checkout, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains("branch refs/heads/feature"), "{listed}");

    // A second checkout of the same pull request reuses the worktree.
    let (code, again) = f.checkout_pull(12, true).await;
    assert_eq!(code, 200, "{again}");
    assert_eq!(again["path"], body["path"]);
}

#[tokio::test]
async fn a_checkout_warns_when_the_head_is_not_the_forges_latest() {
    let f = fixture().await;
    std::fs::write(&f.gh_head, "0000000000000000000000000000000000000000").unwrap();
    let (code, body) = f.checkout_pull(12, true).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(
        body["warning"],
        "This checkout is not on the pull request's latest commit."
    );
    assert!(Path::new(body["path"].as_str().unwrap()).is_dir());
}

#[tokio::test]
async fn an_in_place_checkout_switches_the_project_to_the_pull_request_branch() {
    let f = fixture().await;
    std::fs::write(&f.gh_head, &f.feature_sha).unwrap();
    assert!(!f.branch_list().contains("feature"));
    let (code, body) = f.checkout_pull(12, false).await;
    assert_eq!(code, 200, "{body}");
    let path = PathBuf::from(body["path"].as_str().unwrap());
    assert_eq!(
        std::fs::canonicalize(&path).unwrap(),
        std::fs::canonicalize(&f.checkout).unwrap()
    );
    assert_eq!(
        git_out(&f.checkout, &["branch", "--show-current"]),
        "feature"
    );
    assert_eq!(git_out(&f.checkout, &["rev-parse", "HEAD"]), f.feature_sha);
    assert_eq!(body["warning"], Value::Null);
}

#[tokio::test]
async fn a_pull_request_the_forge_does_not_have_changes_nothing() {
    let f = fixture().await;
    let (code, body) = f.checkout_pull(99999, true).await;
    // The forge's refusal reaches the client as a Git failure (the link route answers 404 for the same case).
    assert_eq!(code, 409, "{body}");
    assert_eq!(body["code"], "git_failed");
    assert!(!f.branch_list().contains("feature"));
    let listed = git_out(&f.checkout, &["worktree", "list", "--porcelain"]);
    assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
}

#[tokio::test]
async fn a_pull_request_whose_head_the_remote_cannot_serve_makes_no_worktree() {
    let f = fixture().await;
    // The remote serves refs/pull/12/head only; 13 has no such ref and its branch is not there.
    let (code, body) = f.checkout_pull(13, true).await;
    assert!(code >= 400, "{code} {body}");
    let listed = git_out(&f.checkout, &["worktree", "list", "--porcelain"]);
    assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
}

#[tokio::test]
async fn working_on_a_pull_request_makes_a_linked_thread_in_its_worktree() {
    let f = fixture().await;
    std::fs::write(&f.gh_head, &f.feature_sha).unwrap();
    let project = f.project().await;
    let (code, thread) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/12/work"),
            json!({ "engine": "codex", "model": null }),
        )
        .await;
    assert_eq!(code, 201, "{thread}");
    assert_eq!(thread["title"], "Feature work");
    assert_eq!(thread["project_id"], project.as_str());
    let worktree = &thread["worktree"];
    assert_eq!(worktree["branch"], "feature");
    assert_eq!(worktree["base"], "main");
    let path = PathBuf::from(worktree["path"].as_str().unwrap());
    assert_eq!(path.file_name().unwrap(), "pr-12");
    assert_eq!(git_out(&path, &["rev-parse", "HEAD"]), f.feature_sha);
    assert_ne!(thread["id"], f.thread.as_str());

    // The new thread is the one that links pull request 12 in this project.
    let linked = f
        .service
        .json(&format!("/api/projects/{project}/pulls/12/linked-threads"))
        .await;
    let ids: Vec<&str> = linked
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [thread["id"].as_str().unwrap()]);
    let log = std::fs::read_to_string(&f.gh_log).unwrap_or_default();
    assert!(log.contains("pr view 12"), "{log}");
}

#[tokio::test]
async fn working_on_a_second_repositorys_pull_request_links_that_repository_only() {
    let f = fixture_with(vec![("ORBYN_MULTI_REPO".to_owned(), "1".to_owned())]).await;
    let project = f.project().await;
    let (second, sha) = f.add_second_repo(&project).await;
    std::fs::write(&f.gh_head, &sha).unwrap();
    let (code, thread) = f
        .service
        .send(
            &format!("/api/projects/{project}/pulls/12/work?repo_id={second}"),
            json!({ "engine": "codex", "model": null }),
        )
        .await;
    assert_eq!(code, 201, "{thread}");
    assert_eq!(thread["title"], "Second feature");
    assert_eq!(thread["project_id"], project.as_str());
    let worktree = &thread["worktree"];
    assert_eq!(worktree["branch"], "feature");
    let path = PathBuf::from(worktree["path"].as_str().unwrap());
    assert_eq!(path.file_name().unwrap(), "pr-12");
    assert_eq!(git_out(&path, &["rev-parse", "HEAD"]), sha);
    assert!(path.join("second-feature.txt").is_file());
    assert!(!f.checkout.join("second-feature.txt").exists());

    // The thread links pull request 12 of the second repository, and the project's own #12 has none.
    let base = format!("/api/projects/{project}/pulls/12/linked-threads");
    let other = f.service.json(&format!("{base}?repo_id={second}")).await;
    let ids: Vec<&str> = other
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [thread["id"].as_str().unwrap()]);
    let primary = f.service.json(&base).await;
    assert!(primary.as_array().unwrap().is_empty(), "{primary}");
}
