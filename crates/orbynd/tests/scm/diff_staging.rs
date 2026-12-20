//! The working diff names which of each file's hunks are already staged.
use crate::support;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, canonical, run_git};

#[tokio::test]
async fn the_diff_route_says_which_hunks_are_staged() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    service.ensure_workspace(dir.path()).await;
    let repo = dir.path().join("app");
    std::fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.email", "t@example.com"]);
    run_git(&repo, &["config", "user.name", "T"]);
    let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
    std::fs::write(repo.join("a.txt"), lines.join("\n") + "\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "first"]);
    let repo = canonical(&repo);
    let (code, project) = service
        .send("/api/projects/add", json!({ "path": repo }))
        .await;
    assert_eq!(code, 201, "{project}");
    let id = project["id"].as_str().unwrap();
    let (code, _) = service
        .send(&format!("/api/projects/{id}/trust"), json!({}))
        .await;
    assert_eq!(code, 200);
    let thread = service.thread(id, "codex").await;

    // The top edit is staged, the bottom one is not.
    let edited = std::fs::read_to_string(repo.join("a.txt"))
        .unwrap()
        .replace("line 3\n", "THREE\n");
    std::fs::write(repo.join("a.txt"), &edited).unwrap();
    run_git(&repo, &["add", "a.txt"]);
    std::fs::write(
        repo.join("a.txt"),
        edited.replace("line 38\n", "THIRTY-EIGHT\n"),
    )
    .unwrap();

    let files = service.json(&format!("/api/threads/{thread}/diff")).await;
    let file = files
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "a.txt")
        .unwrap();
    assert_eq!(file["hunk_staging"], json!(["staged", "none"]), "{file}");
    let totals = service
        .json(&format!("/api/threads/{thread}/turn-totals"))
        .await;
    assert_eq!(totals, json!([]));

    // Staged scope returns only staged hunks; unstaging one hunk removes it from staged scope without touching the working file.
    let staged_files = service
        .json(&format!("/api/threads/{thread}/diff?scope=staged"))
        .await;
    let staged_array = staged_files.as_array().unwrap();
    assert_eq!(staged_array.len(), 1, "{staged_files}");
    let staged_a = &staged_array[0];
    assert_eq!(staged_a["path"], "a.txt");
    assert_eq!(staged_a["hunk_staging"], json!(["staged"]), "{staged_a}");
    assert!(staged_a["patch"].as_str().unwrap().contains("THREE"));
    assert!(!staged_a["patch"].as_str().unwrap().contains("THIRTY-EIGHT"));

    let (unstage_code, _) = service
        .send(
            &format!("/api/threads/{thread}/diff/unstage"),
            json!({ "path": "a.txt", "patch": staged_a["patch"] }),
        )
        .await;
    assert_eq!(unstage_code, 204);

    let after_unstage = service
        .json(&format!("/api/threads/{thread}/diff?scope=staged"))
        .await;
    assert_eq!(after_unstage, json!([]));
    assert!(
        std::fs::read_to_string(repo.join("a.txt"))
            .unwrap()
            .contains("THREE")
    );

    // Other scopes read no index, so they say nothing rather than "nothing staged".
    let thread_scope: Value = service
        .json(&format!("/api/threads/{thread}/diff?scope=thread"))
        .await;
    assert!(
        thread_scope
            .as_array()
            .unwrap()
            .iter()
            .all(|file| file.get("hunk_staging").is_none()),
        "{thread_scope}"
    );
    service.stop().await;
}

#[tokio::test]
async fn the_diff_route_marks_a_staged_hunk_under_any_diff_prefix_setting() {
    for settings in [
        vec![("diff.srcPrefix", "old/"), ("diff.dstPrefix", "new/")],
        vec![("diff.noprefix", "true")],
        vec![("diff.mnemonicPrefix", "true")],
    ] {
        let dir = TempDir::new();
        let service = Service::start(&dir.path().join("data"), Options::default());
        service.ensure_workspace(dir.path()).await;
        let repo = dir.path().join("app");
        std::fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "-q", "-b", "main"]);
        run_git(&repo, &["config", "user.email", "t@example.com"]);
        run_git(&repo, &["config", "user.name", "T"]);
        for (key, value) in &settings {
            run_git(&repo, &["config", key, value]);
        }
        std::fs::write(repo.join("b.txt"), "b\n").unwrap();
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "-q", "-m", "first"]);
        let repo = canonical(&repo);
        let (code, project) = service
            .send("/api/projects/add", json!({ "path": repo }))
            .await;
        assert_eq!(code, 201, "{project}");
        let id = project["id"].as_str().unwrap();
        let (code, _) = service
            .send(&format!("/api/projects/{id}/trust"), json!({}))
            .await;
        assert_eq!(code, 200);
        let thread = service.thread(id, "codex").await;

        std::fs::write(repo.join("b.txt"), "b2\n").unwrap();
        run_git(&repo, &["add", "b.txt"]);

        let files = service.json(&format!("/api/threads/{thread}/diff")).await;
        let file = files
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == "b.txt")
            .unwrap();
        assert_eq!(
            file["hunk_staging"],
            json!(["staged"]),
            "{settings:?} {file}"
        );
        service.stop().await;
    }
}
