//! `POST /api/projects/create` (T3 `createNew`) through the real service, real folders and real Git.
use crate::support;
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Output};
use support::{Options, Service, TempDir};

fn git_output(root: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(root)
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", home.join("git-config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
}

fn git(root: &Path, home: &Path, args: &[&str]) -> String {
    let output = git_output(root, home, args);
    assert!(
        output.status.success(),
        "git {args:?} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn has_head(root: &Path, home: &Path) -> bool {
    let output = git_output(root, home, &["rev-parse", "--verify", "-q", "HEAD"]);
    if output.status.success() {
        return true;
    }
    assert!(
        output.status.code() == Some(1) && output.stderr.is_empty(),
        "git rev-parse --verify -q HEAD failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

/// A service whose Git has the identity a first commit needs, or none at all.
async fn service(dir: &TempDir, identity: bool) -> (Service, std::path::PathBuf) {
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let config = if identity {
        "[user]\n\tname = Fixture\n\temail = fixture@example.invalid\n[commit]\n\tgpgsign = false\n"
    } else {
        "[user]\n\tuseConfigOnly = true\n[commit]\n\tgpgsign = false\n"
    };
    std::fs::write(home.join("git-config"), config).unwrap();
    let options = Options {
        env: vec![
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("USERPROFILE".into(), home.to_string_lossy().into_owned()),
            (
                "GIT_CONFIG_GLOBAL".into(),
                home.join("git-config").to_string_lossy().into_owned(),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ],
        ..Options::default()
    };
    let service = Service::start(&dir.path().join("data"), options);
    service.ensure_workspace(dir.path()).await;
    (service, home)
}

async fn listed(service: &Service, id: &str) -> bool {
    service
        .json("/api/projects")
        .await
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["id"] == id))
}

#[tokio::test]
async fn a_project_with_a_readme_gets_a_file_and_one_first_commit_on_main() {
    let dir = TempDir::new();
    let (service, home) = service(&dir, true).await;
    let (status, project) = service
        .send(
            "/api/projects/create",
            json!({"name":"Hello","readme":true}),
        )
        .await;
    assert_eq!(status, 201, "{project}");
    // The project's name is its folder slug; the README keeps the name as typed.
    assert_eq!(project["name"], "hello");
    let path = Path::new(project["path"].as_str().unwrap());
    assert!(path.ends_with("repo/hello"), "{path:?}");
    assert_eq!(
        std::fs::read_to_string(path.join("README.md")).unwrap(),
        "# Hello\n"
    );
    assert_eq!(git(path, &home, &["branch", "--show-current"]), "main");
    assert_eq!(git(path, &home, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(
        git(path, &home, &["log", "-1", "--format=%s"]),
        "Initial commit"
    );
    assert_eq!(git(path, &home, &["status", "--porcelain"]), "");
    assert!(listed(&service, project["id"].as_str().unwrap()).await);
    service.stop().await;
}

#[tokio::test]
async fn a_project_without_a_readme_is_an_empty_repository_with_no_commit() {
    let dir = TempDir::new();
    let (service, home) = service(&dir, true).await;
    let (status, project) = service
        .send("/api/projects/create", json!({"name":"bare"}))
        .await;
    assert_eq!(status, 201, "{project}");
    let path = Path::new(project["path"].as_str().unwrap());
    assert!(path.join(".git").exists());
    assert!(!path.join("README.md").exists());
    assert_eq!(git(path, &home, &["branch", "--show-current"]), "main");
    assert!(!has_head(path, &home));
    assert!(listed(&service, project["id"].as_str().unwrap()).await);
    service.stop().await;
}

#[tokio::test]
async fn a_failed_first_commit_is_not_returned_and_the_project_and_readme_stand() {
    let dir = TempDir::new();
    let (service, home) = service(&dir, false).await;
    let (status, project) = service
        .send(
            "/api/projects/create",
            json!({"name":"noident","readme":true}),
        )
        .await;
    assert_eq!(status, 201, "{project}");
    let path = Path::new(project["path"].as_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(path.join("README.md")).unwrap(),
        "# noident\n"
    );
    assert!(!has_head(path, &home));
    assert!(project.get("commit_error").is_none() && project.get("commitError").is_none());
    assert!(listed(&service, project["id"].as_str().unwrap()).await);
    service.stop().await;
}

#[tokio::test]
async fn a_chosen_empty_folder_is_used_and_an_occupied_one_is_refused_untouched() {
    let dir = TempDir::new();
    let (service, _home) = service(&dir, true).await;
    let base = dir.path().join("chosen");
    std::fs::create_dir_all(&base).unwrap();
    let target = base.join("Café Notes");
    let (status, project) = service
        .send(
            "/api/projects/create",
            json!({"name":"Café Notes","path":target}),
        )
        .await;
    assert_eq!(status, 201, "{project}");
    assert_eq!(
        Path::new(project["path"].as_str().unwrap()),
        support::canonical(&base).join("Café Notes")
    );
    assert!(target.join(".git").exists());

    let busy = base.join("busy");
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(busy.join("mine.txt"), "keep").unwrap();
    let (status, body) = service
        .send("/api/projects/create", json!({"name":"busy","path":busy}))
        .await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("is not empty"), "{body}");
    assert!(!busy.join(".git").exists());
    assert_eq!(
        std::fs::read_to_string(busy.join("mine.txt")).unwrap(),
        "keep"
    );

    let (status, body) = service
        .send(
            "/api/projects/create",
            json!({"name":"gone","path":base.join("missing/inner")}),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    assert!(!base.join("missing").exists());
    service.stop().await;
}

#[tokio::test]
async fn a_duplicate_name_and_a_path_like_name_are_refused_and_create_nothing() {
    let dir = TempDir::new();
    let (service, _home) = service(&dir, true).await;
    let (status, first) = service
        .send("/api/projects/create", json!({"name":"dup"}))
        .await;
    assert_eq!(status, 201, "{first}");
    let (status, body) = service
        .send("/api/projects/create", json!({"name":"Dup"}))
        .await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("dup already exists."), "{body}");
    let repo = Path::new(first["path"].as_str().unwrap())
        .parent()
        .unwrap()
        .to_owned();
    let before = std::fs::read_dir(&repo).unwrap().count();
    for name in ["../escape", "nested/name", "..", "bad\nname"] {
        let (status, body) = service
            .send("/api/projects/create", json!({"name":name}))
            .await;
        assert_eq!(status, 400, "{name:?}: {body}");
        assert!(
            body.to_string().contains("valid project name"),
            "{name:?}: {body}"
        );
    }
    assert_eq!(std::fs::read_dir(&repo).unwrap().count(), before);
    assert!(!dir.path().join("escape").exists());
    let rows: Value = service.json("/api/projects").await;
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .filter(|r| r["name"] == "dup")
            .count(),
        1
    );
    service.stop().await;
}
