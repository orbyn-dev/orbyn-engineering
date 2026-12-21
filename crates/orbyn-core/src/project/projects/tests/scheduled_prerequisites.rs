use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::TaskPrerequisite;

use super::*;
use crate::conversation::automations::ScheduledPrerequisiteFixture;

async fn trusted_git_project(
    core: &Core,
    dir: &TempDir,
    name: &str,
) -> (orbyn_contracts::Project, std::path::PathBuf) {
    let repo_dir = dir.path().join(name);
    ScheduledPrerequisiteFixture::seed_git_repo(&repo_dir, "main")
        .await
        .unwrap();
    let project = core.add_project(repo_dir.to_str().unwrap()).await.unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    (project, repo_dir)
}

async fn make_due_and_run(core: &Core, task_id: &str, due_unix: i64) {
    let task = core.store.task(task_id).unwrap();
    core.store.save_task(&task, Some(due_unix), None).unwrap();
    core.run_due_tasks().await;
}

#[tokio::test]
async fn legacy_schedule_without_prerequisite_runs_identically() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("legacy", false, None).await.unwrap();
    core.store.trust_project(&project.id, "test").unwrap();

    let task = core.save_task(interval_task(&project.id), "user").unwrap();
    assert!(task.prerequisite.is_none());

    let due = crate::util::unix_now() - 1;
    make_due_and_run(&core, &task.id, due).await;

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert!(
        matches!(
            history[0].outcome.as_str(),
            "queued" | "running" | "completed" | "failed"
        ),
        "expected admitted run, got {}",
        history[0].outcome
    );
    assert!(history[0].thread_id.is_some());
    assert!(history[0].next_run_at.is_some());
    assert_eq!(core.store.list_all_threads(&project.id).unwrap().len(), 1);
}

#[tokio::test]
async fn prerequisite_true_admits_then_false_skips_with_zero_threads_or_provider_calls() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, repo_dir) = trusted_git_project(&core, &dir, "prereq-repo").await;

    let request = ScheduledPrerequisiteFixture::branch_changed_task(
        &project.id,
        None,
        Some("main".into()),
        5,
    );
    let task = core.save_task(request, "user").unwrap();
    assert_eq!(
        task.prerequisite,
        Some(TaskPrerequisite::BranchChanged {
            branch: Some("main".into()),
        })
    );

    // 1. First firing: no prior baseline -> prerequisite is TRUE -> admits and creates thread #1.
    make_due_and_run(&core, &task.id, crate::util::unix_now() - 1).await;
    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert!(
        matches!(
            history[0].outcome.as_str(),
            "queued" | "running" | "completed" | "failed"
        ),
        "expected admitted run, got {}",
        history[0].outcome
    );
    assert!(history[0].thread_id.is_some());
    assert_eq!(core.store.list_all_threads(&project.id).unwrap().len(), 1);

    // 2. Second firing with no new commit -> prerequisite is FALSE -> skips cleanly.
    make_due_and_run(&core, &task.id, crate::util::unix_now() - 1).await;
    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].outcome, "skipped_prerequisite");
    assert!(history[0].thread_id.is_none());
    let reason = history[0].error.as_deref().expect("readable skip reason");
    assert!(
        reason.contains("main") && reason.contains("has not changed"),
        "{reason}"
    );
    let after = core.store.task(&task.id).unwrap();
    assert!(
        after.last_status.starts_with("skipped_prerequisite:"),
        "{}",
        after.last_status
    );
    assert!(history[0].next_run_at.is_some());
    assert_eq!(history[0].next_run_at, after.next_run_at);
    // Zero new threads created and zero new queued work!
    assert_eq!(core.store.list_all_threads(&project.id).unwrap().len(), 1);

    // 3. New commit lands on `main` -> prerequisite is TRUE again -> admits and creates thread #2.
    ScheduledPrerequisiteFixture::commit_file(&repo_dir, "next.txt", "change\n", "second commit")
        .await
        .unwrap();
    make_due_and_run(&core, &task.id, crate::util::unix_now() - 1).await;
    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 3);
    assert!(
        matches!(
            history[0].outcome.as_str(),
            "queued" | "running" | "completed" | "failed"
        ),
        "expected admitted run, got {}",
        history[0].outcome
    );
    assert!(history[0].thread_id.is_some());
    assert_eq!(core.store.list_all_threads(&project.id).unwrap().len(), 2);
}

#[tokio::test]
async fn prerequisite_timeout_fails_closed_without_thread_or_provider() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _repo_dir) = trusted_git_project(&core, &dir, "timeout-repo").await;

    let task = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();

    core.automations.set_timeout(Duration::from_millis(30));
    core.automations.set_delay(Some(Duration::from_millis(250)));

    make_due_and_run(&core, &task.id, crate::util::unix_now() - 1).await;

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].outcome, "prerequisite_error");
    assert!(history[0].thread_id.is_none());
    let reason = history[0].error.as_deref().expect("timeout reason");
    assert!(reason.contains("timed out"), "{reason}");
    let after = core.store.task(&task.id).unwrap();
    assert_eq!(history[0].next_run_at, after.next_run_at);
    assert!(after.next_run_at.is_some());
    assert!(core.store.list_all_threads(&project.id).unwrap().is_empty());
    assert!(
        core.store
            .task_prerequisite_state(&task.id)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn prerequisite_lost_checkout_access_records_error_without_launching() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, repo_dir) = trusted_git_project(&core, &dir, "lost-access-repo").await;

    let task = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();

    // Simulate lost access to the local checkout directory.
    std::fs::remove_dir_all(&repo_dir).unwrap();

    make_due_and_run(&core, &task.id, crate::util::unix_now() - 1).await;

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].outcome, "prerequisite_error");
    assert!(history[0].thread_id.is_none());
    let reason = history[0].error.as_deref().expect("lost access reason");
    assert!(reason.contains("inaccessible"), "{reason}");
    let after = core.store.task(&task.id).unwrap();
    assert_eq!(history[0].next_run_at, after.next_run_at);
    assert!(after.next_run_at.is_some());
    assert!(core.store.list_all_threads(&project.id).unwrap().is_empty());
}

#[tokio::test]
async fn prerequisite_cancellation_is_distinguished_from_unmet_and_error() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _repo_dir) = trusted_git_project(&core, &dir, "cancel-repo").await;

    let task = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();

    core.automations.set_delay(Some(Duration::from_millis(500)));
    core.store
        .save_task(&task, Some(crate::util::unix_now() - 1), None)
        .unwrap();

    let runner = Arc::clone(&core);
    let handle = tokio::spawn(async move {
        runner.run_due_tasks().await;
    });

    // Wait for the prerequisite check to enter the in-flight table, then cancel it.
    core.automations.wait_for_in_flight(&task.id).await;
    assert!(core.automations.cancel(&task.id));
    handle.await.unwrap();

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].outcome, "cancelled");
    assert!(history[0].thread_id.is_none());
    let reason = history[0].error.as_deref().expect("cancel reason");
    assert!(reason.contains("cancelled"), "{reason}");
    let after = core.store.task(&task.id).unwrap();
    assert_eq!(history[0].next_run_at, after.next_run_at);
    assert!(core.store.list_all_threads(&project.id).unwrap().is_empty());
}

#[tokio::test]
async fn duplicate_delivery_and_concurrent_fire_are_idempotent() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _repo_dir) = trusted_git_project(&core, &dir, "dup-repo").await;

    let task = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();

    // Part A: concurrent `run_due_tasks()` calls race on the same due slot.
    core.store
        .save_task(&task, Some(crate::util::unix_now() - 1), None)
        .unwrap();
    let (a, b) = (Arc::clone(&core), Arc::clone(&core));
    tokio::join!(a.run_due_tasks(), b.run_due_tasks());
    assert_eq!(core.task_runs(&task.id).unwrap().len(), 1);
    assert_eq!(core.store.list_all_threads(&project.id).unwrap().len(), 1);

    // Part B: concurrent in-flight manual firings are deduplicated by AutomationRuntime.
    core.automations.set_delay(Some(Duration::from_millis(120)));
    let (c1, c2) = (Arc::clone(&core), Arc::clone(&core));
    let (id1, id2) = (task.id.clone(), task.id.clone());
    let first = tokio::spawn(async move { c1.run_task(&id1).await });
    core.automations.wait_for_in_flight(&task.id).await;
    let second = c2.run_task(&id2).await;
    let _ = first.await.unwrap();
    match second {
        Err(CoreError::PolicyDenied(message)) => {
            assert_eq!(message, "This task is already starting.");
        }
        other => panic!("expected duplicate in-flight refusal, got {other:?}"),
    }
    // Only one new history row (skipped_prerequisite from the first call), none from the duplicate.
    assert_eq!(core.task_runs(&task.id).unwrap().len(), 2);
    assert_eq!(core.store.list_all_threads(&project.id).unwrap().len(), 1);
}

#[tokio::test]
async fn restart_and_missed_trigger_preserve_prerequisite_state_and_schedule_grid() {
    let dir = TempDir::new();
    let core_initial = core(&dir).await;
    let (project, repo_dir) = trusted_git_project(&core_initial, &dir, "restart-repo").await;

    let task = core_initial
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();

    // First firing admits and records the baseline commit SHA.
    make_due_and_run(&core_initial, &task.id, crate::util::unix_now() - 1).await;
    assert_eq!(
        core_initial
            .store
            .list_all_threads(&project.id)
            .unwrap()
            .len(),
        1
    );

    // Restart Core against the same SQLite database.
    let config = core_initial.config.clone();
    drop(core_initial);
    let reopened = Core::open(config).unwrap();

    // Simulate 12 missed 5-minute intervals while offline (reusing #4114 grid verification).
    let start = crate::util::unix_now();
    let anchor = start - 3600;
    make_due_and_run(&reopened, &task.id, anchor).await;

    let history = reopened.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].outcome, "skipped_prerequisite");
    assert!(history[0].thread_id.is_none());
    let after = reopened.store.task(&task.id).unwrap();
    let next = after
        .next_run_at
        .as_deref()
        .and_then(crate::util::parse_time)
        .expect("next eligible run");
    assert_eq!((next - anchor) % 300, 0, "keeps original 5-minute anchor");
    assert!(next > crate::util::unix_now());
    assert_eq!(history[0].next_run_at, after.next_run_at);
    // Second pass does not re-fire the same slot.
    reopened.run_due_tasks().await;
    assert_eq!(reopened.task_runs(&task.id).unwrap().len(), 2);
    assert_eq!(
        reopened.store.list_all_threads(&project.id).unwrap().len(),
        1
    );

    // Once a new commit lands after restart, the next due slot admits and runs once.
    ScheduledPrerequisiteFixture::commit_file(&repo_dir, "after.txt", "ok\n", "post-restart")
        .await
        .unwrap();
    make_due_and_run(&reopened, &task.id, crate::util::unix_now() - 1).await;
    assert_eq!(
        reopened.store.list_all_threads(&project.id).unwrap().len(),
        2
    );
}

#[tokio::test]
async fn trust_check_runs_before_prerequisite_evaluation() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let repo_dir = dir.path().join("untrusted-repo");
    ScheduledPrerequisiteFixture::seed_git_repo(&repo_dir, "main")
        .await
        .unwrap();
    let project = core.add_project(repo_dir.to_str().unwrap()).await.unwrap();
    // Deliberately leave project untrusted.
    let task = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();

    assert!(matches!(
        core.run_task(&task.id).await,
        Err(CoreError::FolderUntrusted)
    ));
    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].outcome, "refused");
    assert!(core.store.list_all_threads(&project.id).unwrap().is_empty());
}

#[tokio::test]
async fn invalid_branch_revision_syntax_is_rejected_at_save_time() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _repo_dir) = trusted_git_project(&core, &dir, "bad-branch-repo").await;

    for invalid in [
        "",
        "-main",
        "HEAD",
        "@",
        "main~1",
        "main^0",
        "main^{commit}",
        "bad:ref",
        "feat..bar",
        "feat@{0}",
        "feat//bar",
        "feat/.hidden",
        "feat/name.lock",
        "has space",
    ] {
        let request = ScheduledPrerequisiteFixture::branch_changed_task(
            &project.id,
            None,
            Some(invalid.into()),
            5,
        );
        assert!(
            matches!(core.save_task(request, "user"), Err(CoreError::Invalid(_))),
            "expected invalid branch '{invalid}' to be rejected"
        );
    }
}

#[tokio::test]
async fn pausing_or_deleting_task_mid_check_cancels_in_flight_prerequisite() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _repo_dir) = trusted_git_project(&core, &dir, "pause-delete-repo").await;

    let task = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();

    // Pause while in flight -> cancels check cleanly, zero threads created.
    core.automations.set_delay(Some(Duration::from_millis(500)));
    core.store
        .save_task(&task, Some(crate::util::unix_now() - 1), None)
        .unwrap();
    let runner = Arc::clone(&core);
    let handle = tokio::spawn(async move {
        runner.run_due_tasks().await;
    });
    core.automations.wait_for_in_flight(&task.id).await;
    core.set_task_enabled(&task.id, false).unwrap();
    handle.await.unwrap();

    let history = core.task_runs(&task.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].outcome, "cancelled");
    assert!(core.store.list_all_threads(&project.id).unwrap().is_empty());

    // Delete while in flight -> cancels check cleanly, zero threads created.
    let task2 = core
        .save_task(
            ScheduledPrerequisiteFixture::branch_changed_task(
                &project.id,
                None,
                Some("main".into()),
                5,
            ),
            "user",
        )
        .unwrap();
    core.store
        .save_task(&task2, Some(crate::util::unix_now() - 1), None)
        .unwrap();
    let runner2 = Arc::clone(&core);
    let handle2 = tokio::spawn(async move {
        runner2.run_due_tasks().await;
    });
    core.automations.wait_for_in_flight(&task2.id).await;
    core.delete_task(&task2.id, "user").unwrap();
    handle2.await.unwrap();
    assert!(core.store.list_all_threads(&project.id).unwrap().is_empty());
}
