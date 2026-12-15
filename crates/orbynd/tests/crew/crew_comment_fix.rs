//! M31: the crew's fix task after a Comment, run for real. A person's Comment on a merge in the
//! after-merge Review queue is stored and admitted as an ordinary scoped task; the fake Claude
//! worker (the only engine that may take a worker here) reads the directive in the comment, writes
//! and commits the file and reports it, and the task reaches `passed`. The proof reads the Run
//! page and the project's own Git, never the store.
//!
//! The merge row is seeded through the debug-only `POST /api/crew/dev/seed-merges` seam (its
//! commits are real); a merge made by a passed crew task is the separate case of #2623. A worker
//! needs the macOS restriction; elsewhere the core refuses one before it starts.

#![cfg(all(any(target_os = "macos", target_os = "linux"), debug_assertions))]

use crate::support;

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup};

fn git(cwd: &Path, args: &[&str]) -> String {
    orbyn_core::crew::fixtures::git(cwd, args).trim().to_owned()
}

fn options(checkout: &Path) -> Options {
    let claude = checkout.parent().unwrap().join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    Options {
        env: vec![
            ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
            ("ORBYN_DEV_SEED_MERGES".to_owned(), "1".to_owned()),
            (
                "ORBYN_FAKE_CHECKOUT".to_owned(),
                checkout.to_string_lossy().into_owned(),
            ),
            (
                "CLAUDE_CONFIG_DIR".to_owned(),
                claude.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    }
}

/// Waits for the fix task's Run page. The fix task is the one task in the crew besides the seeded
/// merge's own, found on the Flow list.
async fn fix_task(service: &Service, lead: &str, seeded: &str) -> String {
    let last = std::sync::Mutex::new(None);
    let path = format!("/api/crew/flow/tasks?crew={lead}");
    support::poll_until(Duration::from_secs(60), || async {
        let tasks = service.json(&path).await;
        if let Some(id) = tasks["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["id"].as_str())
            .find(|id| *id != seeded)
        {
            return Some(id.to_owned());
        }
        *last.lock().unwrap() = Some(tasks);
        None
    })
    .await
    .unwrap_or_else(|| panic!("no fix task was admitted after the Comment: {last:?}"))
}

async fn passed_task(service: &Service, task: &str) -> Value {
    let path = format!("/api/crew/flow/tasks/{task}/run");
    let last = std::sync::Mutex::new(None);
    support::poll_until(Duration::from_secs(60), || async {
        let page = service.json(&path).await;
        match page["state"].as_str().unwrap_or_default() {
            "passed" if page["commit"].is_string() => Some(page),
            "failed" | "changed_approach" | "needs_person" | "stopped" | "cancelled" => {
                panic!("the fix task did not pass: {page}")
            }
            _ => {
                *last.lock().unwrap() = Some(page);
                None
            }
        }
    })
    .await
    .unwrap_or_else(|| panic!("the fix task did not pass in time: {last:?}"))
}

#[tokio::test]
async fn a_comment_on_a_merge_runs_the_crew_fix_task_to_passed() {
    if !orbyn_core::host::confine::supports_checkout_confinement() {
        return;
    }
    let dir = TempDir::new();
    let checkout = dir.path().join("project");
    std::fs::create_dir_all(&checkout).unwrap();
    let checkout = support::canonical(&checkout);
    run_git(&checkout, &["init", "-q", "-b", "main"]);
    run_git(&checkout, &["config", "user.email", "test@example.com"]);
    run_git(&checkout, &["config", "user.name", "Test"]);
    run_git(&checkout, &["config", "commit.gpgsign", "false"]);
    std::fs::create_dir_all(checkout.join("src")).unwrap();
    std::fs::write(checkout.join("src/a.txt"), "base\n").unwrap();
    run_git(&checkout, &["add", "."]);
    run_git(&checkout, &["commit", "-q", "-m", "base"]);
    let before = git(&checkout, &["rev-parse", "HEAD"]);
    // One real merge of a side branch, left checked out: the fix is admitted only on the reviewed merge.
    run_git(&checkout, &["checkout", "-q", "-b", "side"]);
    std::fs::write(checkout.join("src/a.txt"), "changed\n").unwrap();
    run_git(&checkout, &["commit", "-q", "-am", "side"]);
    let candidate = git(&checkout, &["rev-parse", "HEAD"]);
    run_git(&checkout, &["checkout", "-q", "main"]);
    run_git(&checkout, &["merge", "-q", "--no-ff", "-m", "side", "side"]);
    let merge = git(&checkout, &["rev-parse", "HEAD"]);

    let (service, lead) = setup(&dir, options(&checkout), "claude").await;
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .expect("the project")
        .to_owned();
    let (status, seeded) = service
        .send(
            "/api/crew/dev/seed-merges",
            json!({ "repo": project, "lead": lead, "merges": [{
                "branch": "main", "before_commit": before,
                "merge_commit": merge, "candidate": candidate, "pin_model": "default",
            }] }),
        )
        .await;
    assert_eq!(status, 200, "{seeded}");
    let seeded_task = seeded["tasks"][0].as_str().unwrap().to_owned();

    let (status, answer) = service
        .send(
            &format!("/api/crew/autopilot/review/{seeded_task}/comment"),
            json!({
                "merge_commit": merge,
                "text": "Add a second file. [crew-worker:src/fix.txt:the comment is addressed]",
            }),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["review_state"], "commented", "{answer}");

    let task = fix_task(&service, &lead, &seeded_task).await;
    let page = passed_task(&service, &task).await;
    assert_eq!(page["state"], "passed", "{page}");
    let commit = page["commit"].as_str().expect("the Run page's commit");

    // The worker's commit is real, carries the fix task's trailer and stays inside the original files.
    run_git(
        &checkout,
        &["cat-file", "-e", &format!("{commit}^{{commit}}")],
    );
    let message = git(&checkout, &["show", "-s", "--format=%B", commit]);
    assert!(
        message.ends_with(&format!("Orbyn-Task: {task}")),
        "{message}"
    );
    assert_eq!(
        git(&checkout, &["diff", "--name-only", &merge, commit]),
        "src/fix.txt"
    );
    // The fix is a child of the reviewed merge, and the Comment stays stored.
    assert_eq!(git(&checkout, &["rev-parse", &format!("{commit}^")]), merge);
    let queue = service.json("/api/crew/autopilot/review").await;
    assert!(
        !queue.to_string().contains("Comment fix was not admitted"),
        "{queue}"
    );
    service.stop().await;
}
