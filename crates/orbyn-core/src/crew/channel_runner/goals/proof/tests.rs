use super::{GoalProof, matches_check};
use orbyn_contracts::AgUiEvent;
use serde_json::json;

fn proof(kind: &str) -> GoalProof {
    GoalProof {
        kind: kind.into(),
        head: Some("ab123".into()),
        cwd: "/repo".into(),
        baseline: "base123".into(),
        checks: vec!["cargo test".into()],
        failed: false,
        calls: Default::default(),
    }
}

fn command(proof: &mut GoalProof, command: &str, status: i32) {
    proof.observe(&AgUiEvent::ToolCallStart {
        tool_call_id: "tool".into(),
        tool_call_name: "command".into(),
    });
    proof.observe(&AgUiEvent::ToolCallArgs {
        tool_call_id: "tool".into(),
        delta: json!({"command":command, "cwd":"/repo"}).to_string(),
    });
    proof.observe(&AgUiEvent::Custom {
        name: "tool.finished".into(),
        value: json!({"toolCallId":"tool","exitCode":status}),
    });
}

#[test]
fn checks_require_run_scoped_success_for_every_configured_command() {
    let mut check = proof("check");
    assert!(check.verify("VERDICT: PASS").is_err());
    command(&mut check, "cargo test", 0);
    assert!(check.verify("VERDICT: FAIL").is_err());
    assert!(check.verify("VERDICT: FAIL\nVERDICT: PASS").is_err());
    assert!(check.verify("VERDICT: PASS").is_ok());
    check.checks.push("cargo fmt --check".into());
    assert!(check.verify("VERDICT: PASS").is_err());
    let mut failed = proof("check");
    command(&mut failed, "cargo test", 1);
    assert!(failed.verify("VERDICT: PASS").is_err());
    let mut other = proof("check");
    command(&mut other, "echo cargo test", 0);
    assert!(other.verify("VERDICT: PASS").is_err());
}

#[test]
fn a_shell_wrapper_must_run_the_exact_check() {
    let command = |cmd: &str| {
        matches_check(
            &json!({"command":cmd, "cwd":"/repo"}).to_string(),
            "cargo test",
            "/repo",
        )
    };
    assert!(command("/bin/zsh -lc 'cargo test'"));
    assert!(command("pwsh -Command \"cargo test\""));
    assert!(!command("/bin/sh -c 'cargo test || true'"));
    assert!(!command("cargo test && echo good"));
}

#[test]
fn review_needs_an_inspection_and_an_unambiguous_verdict() {
    let mut review = proof("review");
    assert!(review.verify("VERDICT: APPROVE").is_err());
    command(&mut review, "git diff base123...HEAD", 0);
    assert!(review.verify("Nothing to report").is_err());
    assert!(
        review
            .verify("VERDICT: REQUEST_CHANGES\nVERDICT: APPROVE")
            .is_err()
    );
    assert!(
        review
            .verify("Checked the timezone diff.\nVERDICT: APPROVE")
            .is_ok()
    );
    review.observe(&AgUiEvent::Custom {
        name: "tool.outcome".into(),
        value: json!({"toolCallId":"tool","outcome":"failure"}),
    });
    assert!(review.verify("VERDICT: APPROVE").is_err());
}

#[test]
fn review_proof_requires_revision_content_in_the_right_checkout() {
    let review = proof("review");
    let inspect = |command: &str, cwd: &str| {
        review.inspection(&json!({"command":command,"cwd":cwd}).to_string())
    };
    for command in [
        "git diff base123...HEAD",
        "git diff base123 ab123",
        "/bin/zsh -lc 'git diff base123...HEAD'",
    ] {
        assert!(inspect(command, "/repo"), "{command}");
        assert!(!inspect(command, "/other"));
    }
    for command in [
        "git show HEAD:invoice.txt",
        "git diff HEAD^...HEAD",
        "echo done",
        "git status",
        "git show HEAD:README",
        "git show HEAD~1:invoice.txt",
        "git diff HEAD...HEAD",
        "git -C /other show HEAD",
        "git show HEAD && true",
    ] {
        assert!(!inspect(command, "/repo"), "{command}");
    }
    assert!(!review.inspection(r#"{"command":"git show HEAD"}"#));
    assert!(!matches_check(
        r#"{"command":"cargo test","cwd":"/other"}"#,
        "cargo test",
        "/repo"
    ));
}

#[test]
fn incomplete_work_cannot_unlock_its_dependents() {
    let work = proof("work");
    assert!(work.verify("RESULT: BLOCKED").is_err());
    assert!(work.verify("No changes").is_err());
    assert!(work.verify("Updated both files.\nRESULT: DONE").is_ok());
}

#[tokio::test]
async fn verification_rejects_a_different_repository_or_a_dirty_or_stale_checkout() {
    use crate::testing::{TempDir, run_git};

    let dir = TempDir::new();
    let root = dir.path().join("root");
    let worker = dir.path().join("worker");
    let other = dir.path().join("other");
    std::fs::create_dir(&root).unwrap();
    run_git(&root, &["init", "-q"]);
    run_git(
        &root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "base",
        ],
    );
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "--detach",
            worker.to_str().unwrap(),
            "HEAD",
        ],
    );
    run_git(&root, &["clone", "-q", ".", other.to_str().unwrap()]);
    let parent = root.to_str().unwrap();
    let child = worker.to_str().unwrap();
    assert!(super::verify_checkout(parent, child).await.is_ok());
    assert!(
        super::verify_checkout(parent, other.to_str().unwrap())
            .await
            .is_err()
    );
    std::fs::write(worker.join("extra.txt"), "unreviewed data").unwrap();
    assert!(super::verify_checkout(parent, child).await.is_err());
    run_git(&worker, &["add", "extra.txt"]);
    run_git(
        &worker,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "other head",
        ],
    );
    assert!(super::verify_checkout(parent, child).await.is_err());
}
