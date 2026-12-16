//! Codex structured SCM writing test (kept alongside `scm_writing.rs`).
use crate::support;

use serde_json::{Value, json};
use std::path::Path;
use support::{Options, Service, TempDir, run_git};

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
async fn codex_generates_commit_and_pull_request_text_with_hardened_exec() {
    let dir = TempDir::new();
    let record = dir.path().join("one-shot.txt");
    let barrier = dir.path().join("barrier");
    std::fs::write(barrier.with_extension("release"), "release").unwrap();
    let options = Options {
        env: vec![
            (
                "ORBYN_FAKE_SCM_BARRIER".into(),
                barrier.to_str().unwrap().into(),
            ),
            (
                "ORBYN_FAKE_ONE_SHOT_FILE".into(),
                record.to_str().unwrap().into(),
            ),
            (
                "CODEX_HOME".into(),
                dir.path().join("codex").to_str().unwrap().into(),
            ),
            ("HOME".into(), dir.path().to_str().unwrap().into()),
            ("USERPROFILE".into(), dir.path().to_str().unwrap().into()),
        ],
        ..Default::default()
    };
    let cwd = dir.path().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    run_git(&cwd, &["init", "-q", "-b", "main"]);
    run_git(&cwd, &["config", "user.name", "Test"]);
    run_git(&cwd, &["config", "user.email", "test@example.com"]);
    std::fs::write(cwd.join("tracked.txt"), "initial\n").unwrap();
    run_git(&cwd, &["add", "."]);
    run_git(&cwd, &["commit", "-qm", "initial"]);

    let service = Service::start(&dir.path().join("data"), options);
    let project = service.project(&cwd, true).await;
    let thread = service.thread(&project, "codex").await;
    assert_eq!(
        service
            .patch(&thread, json!({"model":"chosen-model"}))
            .await
            .0,
        200
    );

    run_git(&cwd, &["switch", "-qc", "feature"]);
    std::fs::write(cwd.join("tracked.txt"), "codex change\n").unwrap();
    let (status, result) = service
        .send(
            &format!("/api/threads/{thread}/git/action"),
            json!({"commit_message":"","pull_request":{"title":"","body":"","base":"main"}}),
        )
        .await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["phases"][0]["ok"], true, "{result}");
    assert_eq!(
        git(&cwd, &["log", "-1", "--format=%s"]).trim(),
        "feat(git): describe the change"
    );
    let titles: Vec<String> = service
        .audit(&thread)
        .await
        .into_iter()
        .filter(|row| row["action"] == "git.pull_request")
        .map(|row| row["target"].as_str().unwrap().to_owned())
        .rev()
        .collect();
    assert_eq!(titles, ["feat(git): describe the change"]);

    let boundary: Value = serde_json::from_str(
        &std::fs::read_to_string(record.with_extension("writing.json")).unwrap(),
    )
    .unwrap();
    let args: Vec<&str> = boundary["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(args.contains(&"exec"), "{args:?}");
    assert!(args.contains(&"--ephemeral"), "{args:?}");
    assert!(args.contains(&"--skip-git-repo-check"), "{args:?}");
    assert!(args.contains(&"read-only"), "{args:?}");
    assert!(args.contains(&"mcp_servers={}"), "{args:?}");
    assert_ne!(
        Path::new(boundary["cwd"].as_str().unwrap()),
        cwd.as_path(),
        "codex write_text must run in an empty probe dir"
    );
    service.stop().await;
}
