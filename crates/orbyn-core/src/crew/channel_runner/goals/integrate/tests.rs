use super::{CrewGoal, json, prepare, proof};
use crate::testing::{TempDir, run_git};

async fn fixture(conflict: bool) -> (TempDir, CrewGoal) {
    let dir = TempDir::new();
    let root = dir.path();
    let cwd = root.to_str().unwrap();
    run_git(root, &["init", "-q", "-b", "lead"]);
    run_git(root, &["config", "user.name", "Test"]);
    run_git(root, &["config", "user.email", "test@example.com"]);
    run_git(root, &["commit", "-qm", "base", "--allow-empty"]);
    let base = proof::clean_head(cwd).await.unwrap();
    let mut goal: CrewGoal = serde_json::from_value(json!({
        "id":"goal","plan":{"objective":"Both","acceptance":"Both","delivery":"patch","steps":[]},
        "baseline_head":base,"baseline_branch":"lead","checks":["test"],"state":"active","attempts":[],"created_at":"start","updated_at":"now"
    })).unwrap();
    for id in ["one", "two"] {
        run_git(root, &["checkout", "-qb", id, &base]);
        let file = if conflict { "same" } else { id };
        std::fs::write(root.join(file), id).unwrap();
        run_git(root, &["add", file]);
        run_git(root, &["commit", "-qm", id]);
        let tip = proof::clean_head(cwd).await.unwrap();
        goal.plan.steps.push(
            serde_json::from_value(json!({
                "id":id,"kind":"work","title":id,"depends_on":[]
            }))
            .unwrap(),
        );
        goal.attempts.push(
            serde_json::from_value(json!({
                "task_id":id,"step_id":id,"bot_id":id,"bot_name":id,"reason":"independent",
                "state":"succeeded","queued_at":"start","writer_head":tip
            }))
            .unwrap(),
        );
    }
    run_git(root, &["checkout", "-q", "lead"]);
    (dir, goal)
}

#[tokio::test]
async fn combines_both_histories_once_and_ignores_superseded_tips() {
    let (dir, mut goal) = fixture(false).await;
    let cwd = dir.path().to_str().unwrap();
    goal.attempts[1].superseded_at = Some("old".into());
    let plan = prepare(cwd, &goal).await.unwrap();
    assert_eq!(proof::clean_head(cwd).await.unwrap(), goal.baseline_head);
    plan.advance(cwd, || Ok(())).await.unwrap();
    assert!(!dir.path().join("two").exists());
    goal.attempts[1].superseded_at = None;
    let head = prepare(cwd, &goal)
        .await
        .unwrap()
        .advance(cwd, || Ok(()))
        .await
        .unwrap();
    proof::require_writer_history(cwd, &goal, &head)
        .await
        .unwrap();
    for name in ["one", "two"] {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(name)).unwrap(),
            name
        );
    }
    let retry = prepare(cwd, &goal)
        .await
        .unwrap()
        .advance(cwd, || Ok(()))
        .await
        .unwrap();
    assert_eq!(retry, head);
}

#[tokio::test]
async fn second_conflict_leaves_first_writer_unapplied() {
    let (dir, goal) = fixture(true).await;
    let cwd = dir.path().to_str().unwrap();
    assert!(prepare(cwd, &goal).await.is_err());
    assert_eq!(proof::clean_head(cwd).await.unwrap(), goal.baseline_head);
    assert!(!dir.path().join("same").exists());
}

#[tokio::test]
async fn refuses_dirty_checkout_changed_authority_and_unaccepted_parent() {
    let (dir, goal) = fixture(false).await;
    let cwd = dir.path().to_str().unwrap();
    let plan = prepare(cwd, &goal).await.unwrap();
    assert!(
        plan.advance(cwd, || Err(super::invalid("paused")))
            .await
            .is_err()
    );
    let plan = prepare(cwd, &goal).await.unwrap();
    let local = dir.path().join("local");
    std::fs::write(&local, "mine").unwrap();
    assert!(plan.advance(cwd, || Ok(())).await.is_err());
    assert!(prepare(cwd, &goal).await.is_err());
    assert_eq!(std::fs::read_to_string(&local).unwrap(), "mine");
    std::fs::remove_file(local).unwrap();
    assert_eq!(proof::clean_head(cwd).await.unwrap(), goal.baseline_head);
    let plan = prepare(cwd, &goal).await.unwrap();
    run_git(dir.path(), &["commit", "--allow-empty", "-qm", "unrelated"]);
    let unrelated = proof::clean_head(cwd).await.unwrap();
    assert!(plan.advance(cwd, || Ok(())).await.is_err());
    assert!(prepare(cwd, &goal).await.is_err());
    assert_eq!(proof::clean_head(cwd).await.unwrap(), unrelated);
}

#[tokio::test]
async fn rejects_extra_refs_live_work_and_custom_drivers() {
    assert!(
        serde_json::from_value::<super::super::Action>(json!({
            "action":"integrate","goal_id":"goal","head":"one"
        }))
        .is_err()
    );
    let (dir, mut goal) = fixture(false).await;
    let cwd = dir.path().to_str().unwrap();
    goal.attempts[1].state = "running".into();
    let tip = goal.attempts[1].writer_head.take();
    assert!(prepare(cwd, &goal).await.is_err());
    goal.attempts[1].state = "succeeded".into();
    goal.attempts[1].writer_head = Some("two".into());
    assert!(prepare(cwd, &goal).await.is_err());
    goal.attempts[1].writer_head = tip;
    run_git(dir.path(), &["config", "merge.custom.driver", "true"]);
    assert!(prepare(cwd, &goal).await.is_err());
    assert_eq!(proof::clean_head(cwd).await.unwrap(), goal.baseline_head);
}

#[tokio::test]
async fn same_commit_on_another_branch_cannot_receive_the_goal() {
    let (dir, mut goal) = fixture(false).await;
    let root = dir.path();
    let cwd = root.to_str().unwrap();
    let (branch, base) = super::pin_checkout(cwd).await.unwrap();
    assert_eq!(branch, "lead");
    assert_eq!(base, goal.baseline_head);
    let plan = prepare(cwd, &goal).await.unwrap();
    run_git(root, &["checkout", "-qb", "personal"]);
    assert_eq!(proof::clean_head(cwd).await.unwrap(), base);
    assert!(prepare(cwd, &goal).await.is_err());
    assert!(plan.advance(cwd, || Ok(())).await.is_err());
    assert_eq!(super::branch(root).await.unwrap(), "personal");
    assert_eq!(proof::clean_head(cwd).await.unwrap(), base);
    run_git(root, &["checkout", "-q", "lead"]);
    goal.baseline_branch = None;
    assert!(prepare(cwd, &goal).await.is_err());
    assert_eq!(proof::clean_head(cwd).await.unwrap(), base);
}

#[tokio::test]
async fn clean_status_during_a_sequencer_operation_never_advances_the_branch() {
    let (dir, goal) = fixture(false).await;
    let root = dir.path();
    let cwd = root.to_str().unwrap();
    let plan = prepare(cwd, &goal).await.unwrap();
    let sequencer = root.join(".git/sequencer");
    std::fs::create_dir(&sequencer).unwrap();
    assert_eq!(proof::clean_head(cwd).await.unwrap(), goal.baseline_head);
    assert!(super::pin_checkout(cwd).await.is_err());
    assert!(prepare(cwd, &goal).await.is_err());
    assert!(plan.advance(cwd, || Ok(())).await.is_err());
    assert!(sequencer.is_dir());
    assert_eq!(proof::clean_head(cwd).await.unwrap(), goal.baseline_head);
    assert!(!root.join("one").exists());
}
