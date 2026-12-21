use super::{GoalProof, matches_check};
use orbyn_contracts::AgUiEvent;
use serde_json::json;

fn proof(kind: &str) -> GoalProof {
    GoalProof {
        kind: kind.into(),
        head: Some("ab123".into()),
        writer_base: None,
        cwd: "/repo".into(),
        baseline: "base123".into(),
        checks: vec!["cargo test".into()],
        failed: false,
        policy_violation: None,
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

#[tokio::test]
async fn writer_receipt_uses_observed_commits_and_rejects_dirty_or_unleased_changes() {
    use super::{clean_head, writer_evidence};
    use crate::testing::{TempDir, run_git};

    let dir = TempDir::new();
    let root = dir.path();
    let cwd = root.to_str().unwrap();
    run_git(root, &["init", "-q"]);
    run_git(root, &["config", "user.name", "Test"]);
    run_git(root, &["config", "user.email", "test@example.com"]);
    run_git(root, &["commit", "-qm", "base", "--allow-empty"]);
    let base = clean_head(cwd).await.unwrap();
    let owned = ["src/".to_owned()];
    let summary = "Nothing to change.\nRESULT: DONE";
    assert_eq!(
        writer_evidence(cwd, &base, &owned, summary)
            .await
            .unwrap()
            .report,
        summary
    );

    let forged = writer_evidence(cwd, &base, &owned, "Commit fake\nRESULT: DONE")
        .await
        .unwrap();
    assert!(forged.tip.is_none());
    assert!(!forged.report.starts_with("Commit "));
    run_git(root, &["config", "status.showUntrackedFiles", "no"]);
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/export.txt"), "server").unwrap();
    assert!(writer_evidence(cwd, &base, &owned, summary).await.is_err());
    run_git(root, &["add", "."]);
    assert!(writer_evidence(cwd, &base, &owned, summary).await.is_err());
    run_git(root, &["commit", "-qm", "add module"]);
    let tip = clean_head(cwd).await.unwrap();
    let receipt = writer_evidence(cwd, &base, &owned, "Commit bogus\nRESULT: DONE")
        .await
        .unwrap();
    assert_eq!(receipt.tip.as_ref(), Some(&tip));
    assert_eq!(
        receipt.report.lines().next().unwrap(),
        format!("Commit {tip}")
    );
    assert_eq!(
        receipt.report.lines().nth(1).unwrap(),
        format!("Base {base}")
    );
    assert!(
        writer_evidence(cwd, &tip, &["src/**".into()], summary)
            .await
            .is_ok()
    );
    assert!(
        writer_evidence(cwd, &base, &["src/*.txt".into()], summary)
            .await
            .is_err()
    );
    assert!(
        writer_evidence(cwd, &base, &["src-other/".into()], summary)
            .await
            .is_err()
    );

    run_git(root, &["mv", "src/export.txt", "other.txt"]);
    run_git(root, &["commit", "-qm", "move module"]);
    for paths in [&owned, &["other.txt".into()]] {
        let error = writer_evidence(cwd, &tip, paths, summary)
            .await
            .unwrap_err();
        assert!(
            error
                .public_message()
                .contains("outside its assigned owned_paths")
        );
    }
    assert!(
        writer_evidence(cwd, &tip, &["src/**".into(), "other.txt".into()], summary)
            .await
            .is_ok()
    );
    assert!(
        writer_evidence(cwd, &tip, &["**".into()], summary)
            .await
            .is_ok()
    );
    let future = clean_head(cwd).await.unwrap();
    run_git(root, &["checkout", "--detach", &tip]);
    assert!(
        writer_evidence(cwd, &future, &["**".into()], summary)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn candidate_must_include_both_writers_and_retries_cannot_adopt_a_rejected_tip() {
    use super::{clean_head, require_writer_history, writer_evidence, writer_start};
    use crate::crew::goal::{self, Claim};
    use crate::testing::{TempDir, run_git};

    let dir = TempDir::new();
    let root = dir.path().join("lead");
    std::fs::create_dir(&root).unwrap();
    let parent = root.to_str().unwrap();
    run_git(&root, &["init", "-q"]);
    run_git(&root, &["config", "user.name", "Test"]);
    run_git(&root, &["config", "user.email", "test@example.com"]);
    run_git(&root, &["commit", "-qm", "base", "--allow-empty"]);
    let plan = serde_json::from_value(json!({
        "objective":"Export invoices", "acceptance":"Combined patch", "delivery":"patch",
        "steps":[
            {"id":"api","kind":"work","title":"Add export","depends_on":[]},
            {"id":"ui","kind":"work","title":"Add button","depends_on":[]},
            {"id":"test","kind":"check","title":"Check","depends_on":["api","ui"]},
            {"id":"review","kind":"review","title":"Review","depends_on":["api","ui"]}
        ]
    }))
    .unwrap();
    let mut goal = goal::new(plan, None).unwrap();
    goal.baseline_head = clean_head(parent).await.unwrap();
    let commit = |path: &std::path::Path, name: &str| {
        std::fs::write(path.join(name), name).unwrap();
        run_git(path, &["add", name]);
        run_git(path, &["commit", "-qm", name]);
    };
    let branch = |step: &str| crate::crew::worktree::bot_worktree_purpose("thread", step).unwrap();
    for step in ["api", "ui"] {
        let path = dir.path().join(step);
        let worker = path.to_str().unwrap();
        run_git(
            &root,
            &["worktree", "add", "-b", &branch(step), worker, "HEAD"],
        );
        let base = writer_start(parent, worker, &goal, &branch(step))
            .await
            .unwrap();
        commit(&path, step);
        let tip = clean_head(worker).await.unwrap();
        goal::claim(
            &mut goal,
            Claim {
                step_id: step,
                task_id: step,
                bot_id: step,
                bot_name: step,
                reason: "Owns file",
                bot: None,
            },
        )
        .unwrap();
        goal::mark(&mut goal, step, "running", None).unwrap();
        goal::mark(
            &mut goal,
            step,
            "succeeded",
            Some(&format!("Commit {tip}\nBase {base}")),
        )
        .unwrap();
        // Even a perfectly formatted summary is not a service receipt.
        assert!(
            writer_start(parent, worker, &goal, &branch(step))
                .await
                .is_err()
        );
        let proof = writer_evidence(worker, &base, &[step.into()], "RESULT: DONE")
            .await
            .unwrap();
        goal.attempts.last_mut().unwrap().writer_head = proof.tip;
        assert_eq!(
            writer_start(parent, worker, &goal, &branch(step))
                .await
                .unwrap(),
            tip
        );
    }
    let api = goal.attempts[0].writer_head.clone().unwrap();
    let ui = goal.attempts[1].writer_head.clone().unwrap();
    run_git(&root, &["merge", "--ff-only", &api]);
    let error = require_writer_history(parent, &goal, &api)
        .await
        .unwrap_err();
    assert!(error.public_message().contains(&ui));
    goal.attempts[1].superseded_at = Some("retired".into());
    require_writer_history(parent, &goal, &api).await.unwrap();
    goal.attempts[1].superseded_at = None;
    run_git(&root, &["merge", "--no-edit", &ui]);
    let combined = clean_head(parent).await.unwrap();
    require_writer_history(parent, &goal, &combined)
        .await
        .unwrap();

    // A second goal on the same thread must start from its pinned baseline, even
    // when the lead has moved ahead. A dirty sibling and a different bot's
    // branch cannot be advanced, and no checkout gets reset to discard work.
    let mut next = goal::new(goal.plan.clone(), None).unwrap();
    next.baseline_head = combined.clone();
    commit(&root, "later.txt");
    let lead_tip = clean_head(parent).await.unwrap();
    let ui_path = dir.path().join("ui");
    let ui_worker = ui_path.to_str().unwrap();
    std::fs::write(ui_path.join("unsaved.txt"), "keep").unwrap();
    assert!(
        writer_start(parent, ui_worker, &next, &branch("ui"))
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(ui_path.join("unsaved.txt")).unwrap(),
        "keep"
    );
    std::fs::remove_file(ui_path.join("unsaved.txt")).unwrap();
    assert_eq!(clean_head(ui_worker).await.unwrap(), ui);
    // Even a linked checkout on the right branch may itself host the lead.
    assert!(
        super::advance_writer(ui_worker, ui_worker, &branch("ui"), &ui, &combined)
            .await
            .is_err()
    );
    assert!(
        writer_start(parent, ui_worker, &next, &branch("api"))
            .await
            .is_err()
    );
    assert_eq!(clean_head(ui_worker).await.unwrap(), ui);
    assert_eq!(
        writer_start(parent, ui_worker, &next, &branch("ui"))
            .await
            .unwrap(),
        combined
    );
    assert_eq!(clean_head(ui_worker).await.unwrap(), combined);
    assert!(!ui_path.join("later.txt").exists());
    assert_eq!(clean_head(parent).await.unwrap(), lead_tip);

    let path = dir.path().join("api");
    let worker = path.to_str().unwrap();
    commit(&path, "unexpected.txt");
    assert!(
        writer_evidence(worker, &api, &["api".into()], "RESULT: DONE")
            .await
            .is_err()
    );
    let rejected = clean_head(worker).await.unwrap();
    assert!(
        writer_start(parent, worker, &goal, &branch("api"))
            .await
            .is_err()
    );
    assert!(
        writer_start(parent, worker, &next, &branch("api"))
            .await
            .is_err()
    );
    assert_eq!(clean_head(worker).await.unwrap(), rejected);
    assert!(path.join("unexpected.txt").exists());
}

#[test]
fn read_only_tester_proof_rejects_write_tools_and_unlisted_commands() {
    let mut with_write_tool = proof("check");
    command(&mut with_write_tool, "cargo test", 0);
    with_write_tool.observe(&AgUiEvent::ToolCallStart {
        tool_call_id: "edit-1".into(),
        tool_call_name: "MultiEdit".into(),
    });
    assert_eq!(
        with_write_tool.verify("VERDICT: PASS"),
        Err("Read-only verification role invoked a disallowed tool.")
    );

    let mut review_with_edit = proof("review");
    command(&mut review_with_edit, "git diff base123...HEAD", 0);
    review_with_edit.observe(&AgUiEvent::ToolCallStart {
        tool_call_id: "edit-2".into(),
        tool_call_name: "str_replace_editor".into(),
    });
    assert_eq!(
        review_with_edit.verify("VERDICT: APPROVE"),
        Err("Read-only verification role invoked a disallowed tool.")
    );

    let mut with_unlisted_cmd = proof("check");
    command(&mut with_unlisted_cmd, "cargo test", 0);
    with_unlisted_cmd.observe(&AgUiEvent::ToolCallStart {
        tool_call_id: "extra-cmd".into(),
        tool_call_name: "run_command".into(),
    });
    with_unlisted_cmd.observe(&AgUiEvent::ToolCallArgs {
        tool_call_id: "extra-cmd".into(),
        delta: json!({"command": "touch hacked.txt", "cwd": "/repo"}).to_string(),
    });
    with_unlisted_cmd.observe(&AgUiEvent::Custom {
        name: "tool.finished".into(),
        value: json!({"toolCallId": "extra-cmd", "exitCode": 0}),
    });
    assert!(with_unlisted_cmd.verify("VERDICT: PASS").is_err());
}

#[test]
fn completion_proof_rejects_self_reviewed_work() {
    use orbyn_contracts::{CrewGoalAttempt, CrewGoalPlan};
    let plan: CrewGoalPlan = serde_json::from_value(json!({
        "objective": "Verify independent review at completion proof",
        "acceptance": "Independent review passes",
        "delivery": "patch",
        "steps": [
            {"id": "work", "title": "Work", "kind": "work", "depends_on": []},
            {"id": "check", "title": "Check", "kind": "check", "depends_on": ["work"]},
            {"id": "review", "title": "Review", "kind": "review", "depends_on": ["work"]}
        ]
    }))
    .unwrap();
    let head = "c".repeat(40);
    let make_attempt = |step: &str, task: &str, bot: &str, evidence: String| CrewGoalAttempt {
        task_id: task.into(),
        step_id: step.into(),
        attempt_number: Some(1),
        bot_id: bot.into(),
        bot_name: bot.into(),
        reason: "step".into(),
        wait_reason: None,
        provider: Some("codex".into()),
        model: Some("gpt-5.4".into()),
        effort: None,
        state: "succeeded".into(),
        queued_at: "2026-12-21T00:00:00Z".into(),
        started_at: Some("2026-12-21T00:01:00Z".into()),
        ended_at: Some("2026-12-21T00:02:00Z".into()),
        evidence: Some(evidence),
        writer_head: (step == "work").then(|| head.clone()),
        superseded_at: None,
    };

    let mut self_reviewed = orbyn_crew::goal::new(plan.clone(), None).unwrap();
    self_reviewed.attempts = vec![
        make_attempt("work", "t-w", "bot-author", "RESULT: DONE".into()),
        make_attempt(
            "check",
            "t-c",
            "bot-tester",
            format!("Verified HEAD {head}\nVERDICT: PASS"),
        ),
        make_attempt(
            "review",
            "t-r",
            "bot-author",
            format!("Verified HEAD {head}\nVERDICT: APPROVE"),
        ),
    ];
    assert!(super::require_verified(&self_reviewed, &head, true).is_err());

    self_reviewed.attempts[2].bot_id = "bot-reviewer".into();
    assert!(super::require_verified(&self_reviewed, &head, true).is_ok());
}
