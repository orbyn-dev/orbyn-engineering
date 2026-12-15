//! A crew worker's process runs under a restriction, or is not started. The fake engine
//! starts no process, so this checks what the run manager hands a driver and what a
//! start says where no restriction exists; `host::confine` runs the real restriction.

use std::sync::Arc;

use serde_json::json;

use crate::crew::tests::support::harness::{Turn, brief, key, world_confined};
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
use crate::host::confine::UNSUPPORTED_PLATFORM;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn a_worker_run_is_handed_rules_that_deny_the_data_folder_but_not_its_own_run_folder() {
    let w = world_confined(Arc::new(|_, _| Turn::Hang)).await;
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    let worker = w.worker(answer["task"].as_str().unwrap());
    w.until("the worker's run started", |w| {
        w.confines.lock().unwrap().iter().any(|(t, _)| *t == worker)
    })
    .await;
    let rules = w
        .confines
        .lock()
        .unwrap()
        .iter()
        .find(|(thread, _)| *thread == worker)
        .and_then(|(_, rules)| rules.clone())
        .expect("a worker's run carries its restriction");
    let data = std::fs::canonicalize(&w.core.config.data_dir).unwrap();
    assert_eq!(rules.data, data);
    assert!(rules.run_dir.starts_with(data.join("runs")), "{rules:?}");
    let repo = std::fs::canonicalize(&w.repo).unwrap();
    assert!(rules.allow_write.contains(&repo), "{rules:?}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn a_codex_home_is_removed_when_its_task_ends() {
    let w = world_confined(Arc::new(|_, _| Turn::Hang)).await;
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap();
    let home = crate::host::confine::home_path(&w.core.config.data_dir, id)
        .expect("a task id names a home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("auth.json"), "fake auth for the test").unwrap();
    w.core
        .crew_cancel_task(id, None, "user")
        .await
        .expect("a person cancels the task");
    assert!(!home.exists(), "the task's private Codex home stayed");
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[tokio::test]
async fn a_worker_is_refused_where_no_restriction_exists() {
    let w = world_confined(Arc::new(|_, _| Turn::Hang)).await;
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(error, "{answer}");
    assert!(
        answer.to_string().contains(UNSUPPORTED_PLATFORM),
        "{answer}"
    );
    // Refused up front: no task was stored.
    let tasks: i64 = w
        .core
        .store
        .reader()
        .query_row("SELECT COUNT(*) FROM crew_tasks", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tasks, 0);
    assert!(
        w.confines.lock().unwrap().is_empty(),
        "no process was asked for"
    );
    assert!(w.prompts.lock().unwrap().is_empty());
}
