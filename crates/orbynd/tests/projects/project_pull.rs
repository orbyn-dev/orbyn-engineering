//! `POST /api/projects/{id}/pull` through the real service (R5 `vcs.pull`): it says what it did. A checkout already at its
//! upstream answers `up_to_date`; one behind answers `pulled` and the files arrive; the answer names the branch and the ref it
//! tracks. A dirty checkout is still refused before anything runs.

use crate::support;

use std::path::Path;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, canonical, run_git};

fn identity(path: &Path) {
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    run_git(path, &["config", "commit.gpgsign", "false"]);
}

/// A bare origin, a clone with `main` tracking it, and a second clone that can push to the origin.
fn remote_and_clones(dir: &TempDir) -> (std::path::PathBuf, std::path::PathBuf) {
    let origin = dir.path().join("origin.git");
    run_git(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", "origin.git"],
    );
    let work = dir.path().join("work");
    run_git(
        dir.path(),
        &["clone", "-q", origin.to_str().unwrap(), "work"],
    );
    identity(&work);
    run_git(&work, &["checkout", "-q", "-B", "main"]);
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    run_git(&work, &["add", "."]);
    run_git(&work, &["commit", "-q", "-m", "first"]);
    run_git(&work, &["push", "-q", "-u", "origin", "main"]);
    let other = dir.path().join("other");
    run_git(
        dir.path(),
        &["clone", "-q", origin.to_str().unwrap(), "other"],
    );
    identity(&other);
    (work, other)
}

async fn pull(service: &Service, project: &str) -> (u16, Value) {
    service
        .send(&format!("/api/projects/{project}/pull"), json!({}))
        .await
}

#[tokio::test]
async fn a_project_pull_says_whether_it_pulled_or_was_up_to_date() {
    let dir = TempDir::new();
    let (work, other) = remote_and_clones(&dir);
    let service = Service::start(&dir.path().join("data"), Options::default());
    let project = service.project(&canonical(&work), true).await;

    let (status, body) = pull(&service, &project).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "status": "up_to_date", "branch": "main", "upstream": "origin/main" })
    );

    // Someone else pushes; the checkout is now behind and the pull brings it in.
    std::fs::write(other.join("b.txt"), "two\n").unwrap();
    run_git(&other, &["add", "."]);
    run_git(&other, &["commit", "-q", "-m", "second"]);
    run_git(&other, &["push", "-q", "origin", "main"]);
    let (status, body) = pull(&service, &project).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "status": "pulled", "branch": "main", "upstream": "origin/main" })
    );
    assert!(work.join("b.txt").exists(), "the pull brought the file in");

    // A second pull has nothing to bring.
    let (_, again) = pull(&service, &project).await;
    assert_eq!(again["status"], "up_to_date", "{again}");

    // Local changes are refused before git runs, as before.
    std::fs::write(work.join("a.txt"), "edited\n").unwrap();
    let (status, refused) = pull(&service, &project).await;
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["message"], "This checkout has local changes.");
    service.stop().await;
}

#[tokio::test]
async fn a_pull_runs_without_the_tracking_ref_and_on_a_branch_with_no_commit() {
    let dir = TempDir::new();
    let (work, other) = remote_and_clones(&dir);
    let service = Service::start(&dir.path().join("data"), Options::default());

    // The branch still tracks origin/main but its remote-tracking ref is gone: the pull's own fetch brings it back.
    run_git(&work, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let project = service.project(&canonical(&work), true).await;
    let (status, body) = pull(&service, &project).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["upstream"], "origin/main", "{body}");
    assert_eq!(body["status"], "up_to_date", "{body}");

    // A branch with no commit yet, its upstream configured: the pull creates the branch.
    let fresh = dir.path().join("fresh");
    std::fs::create_dir(&fresh).unwrap();
    run_git(&fresh, &["init", "-q", "-b", "main"]);
    identity(&fresh);
    run_git(
        &fresh,
        &[
            "remote",
            "add",
            "origin",
            dir.path().join("origin.git").to_str().unwrap(),
        ],
    );
    run_git(&fresh, &["config", "branch.main.remote", "origin"]);
    run_git(&fresh, &["config", "branch.main.merge", "refs/heads/main"]);
    let project = service.project(&canonical(&fresh), true).await;
    let (status, body) = pull(&service, &project).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "status": "pulled", "branch": "main", "upstream": "origin/main" })
    );
    assert!(fresh.join("a.txt").exists());
    let _ = other;
    service.stop().await;
}

#[tokio::test]
async fn a_pull_names_the_upstream_through_the_remotes_fetch_mapping() {
    let dir = TempDir::new();
    let (work, _other) = remote_and_clones(&dir);
    let service = Service::start(&dir.path().join("data"), Options::default());

    let project = service.project(&canonical(&work), true).await;
    // Only `merge` is set: git's own pull refuses it, so the route says the branch has no upstream.
    run_git(&work, &["config", "--unset", "branch.main.remote"]);
    let (status, body) = pull(&service, &project).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["message"], "This branch has no upstream to pull from.");

    // The remote's branches land under another name, and the tracking ref is not there yet.
    run_git(&work, &["config", "branch.main.remote", "origin"]);
    run_git(
        &work,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/company/*",
        ],
    );
    run_git(&work, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let (status, body) = pull(&service, &project).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["upstream"], "company/main", "{body}");
    service.stop().await;
}
