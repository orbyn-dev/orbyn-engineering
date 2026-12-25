//! Codex structured SCM writing test (kept alongside `scm_writing.rs`).
use super::scm_writing::{fixture_with_head, git, pull_titles};
use crate::support::run_git;

use serde_json::{Value, json};
use std::path::Path;

#[tokio::test]
async fn codex_generates_commit_and_pull_request_text_with_hardened_exec() {
    let (dir, service, thread, record) = fixture_with_head("codex", true).await;
    let cwd = dir.path().join("project");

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
    assert_eq!(
        pull_titles(&service, &thread).await,
        ["feat(git): describe the change"]
    );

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
