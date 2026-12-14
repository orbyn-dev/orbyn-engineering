//! The explorer's move refusal above 20,000 entries, through the real service (frame explorer-op-drag-large): a folder
//! holding more than 20,000 entries is answered `400 invalid_input` with its own sentence and stays where it was.

use crate::support;

use support::{Options, Service, TempDir, run_git};

#[tokio::test]
async fn a_folder_above_twenty_thousand_entries_is_refused_and_stays_in_place() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    run_git(&folder, &["init", "-q", "-b", "main"]);
    run_git(&folder, &["config", "user.email", "t@example.com"]);
    run_git(&folder, &["config", "user.name", "T"]);
    std::fs::write(folder.join("a.txt"), "one\n").unwrap();
    run_git(&folder, &["add", "."]);
    run_git(&folder, &["commit", "-q", "-m", "first"]);
    let big = folder.join("big");
    std::fs::create_dir_all(&big).unwrap();
    for n in 0..=20_000 {
        std::fs::write(big.join(format!("f{n}")), "").unwrap();
    }
    let project = service.project(&folder, true).await;
    let listed = service
        .json(&format!("/api/projects/{project}/worktrees"))
        .await;
    let worktree = listed["worktrees"][0]["id"].as_str().unwrap().to_owned();
    let route = format!("/api/projects/{project}/worktrees/{worktree}/file-actions");
    let response = service
        .post(&route)
        .json(&serde_json::json!({"action":"move", "path":"big", "destination":"moved"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let answer: serde_json::Value = response.json().await.unwrap();
    assert_eq!(answer["code"], "invalid_input", "{answer}");
    assert_eq!(
        answer["message"], "This folder is too large to move here.",
        "{answer}"
    );
    assert!(big.join("f20000").exists() && !folder.join("moved").exists());
}
