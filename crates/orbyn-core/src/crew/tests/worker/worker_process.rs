//! A process a worker leaves behind is gone before the checks run (#436, box 4).
//!
//! The fake engine starts, for each of a worker's turns, a process that the turn leaves behind: nothing but the process
//! group it inherited (Unix) or the job object it inherited (Windows) still ends it. The turn's end kills that group, and
//! the answer key's own command check asks whether it is still running at the moment the checks run.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

#[cfg(unix)]
use crate::crew::tests::support::harness::leftover_process;
use crate::crew::tests::support::harness::{
    Turn, brief, key as standard_key, world_with_a_leftover,
};

/// The standard answer key, whose command check asks what the test needs to know: whether the process the worker's turn
/// left behind is still running while the checks run. The rest of the key stays every other task's, so nothing about it
/// is under test here.
fn key_that_looks_for(dir: &Path, pid_file: &Path, marker: &Path) -> Value {
    let mut key = standard_key();
    key["checks"][1]["params"]["run"] = json!(probe(dir, pid_file, marker));
    key
}

/// Writes the probe where both shells can run it as one command, and returns the line the check runs. A script keeps the
/// probe's own quotes and redirections out of the check's command line.
#[cfg(unix)]
fn probe(dir: &Path, pid_file: &Path, marker: &Path) -> String {
    let at = dir.join("probe.sh");
    std::fs::write(
        &at,
        format!(
            "p=$(cat '{pid}' 2>/dev/null)\n\
             if [ -z \"$p\" ]; then echo nopid > '{mark}'\n\
             elif kill -0 \"$p\" 2>/dev/null; then echo alive > '{mark}'\n\
             else echo gone > '{mark}'\n\
             fi\n",
            pid = pid_file.display(),
            mark = marker.display()
        ),
    )
    .unwrap();
    format!("sh '{}'", at.display())
}

/// Windows has no `kill -0`: the task list answers for a pid the same way. The script is named by a bare path, with no
/// quotes: a Windows command line cannot carry a double quote here (the argument is quoted for the MSVCRT rules, which
/// `cmd.exe` reads literally), so the probe's own quotes stay inside the script file.
#[cfg(windows)]
fn probe(dir: &Path, pid_file: &Path, marker: &Path) -> String {
    let at = dir.join("probe.cmd");
    std::fs::write(
        &at,
        format!(
            "@echo off\r\n\
             set /p pid=<\"{pid}\"\r\n\
             if not defined pid (echo nopid>\"{mark}\" & exit /b 0)\r\n\
             tasklist /FI \"PID eq %pid%\" /NH | findstr /C:\"%pid%\" >nul\r\n\
             if errorlevel 1 (echo gone>\"{mark}\") else (echo alive>\"{mark}\")\r\n",
            pid = pid_file.display(),
            mark = marker.display()
        ),
    )
    .unwrap();
    at.display().to_string()
}

#[tokio::test]
async fn a_process_a_worker_left_behind_is_gone_before_the_checks_run() {
    let dir = crate::testing::TempDir::new();
    let pid_file = dir.path().join("leftover.pid");
    let marker = dir.path().join("as-the-checks-saw-it.txt");
    // The worker reports, then keeps its turn open until the test says so: the process it left behind is alive while the
    // turn runs, so only the turn's end can make it gone.
    let release = Arc::new(tokio::sync::Notify::new());
    let held = release.clone();
    let w = world_with_a_leftover(
        Arc::new(move |turn, checkout| {
            if turn == 0 {
                // The work the brief asks for, so the scope check has a leased change to pass on.
                std::fs::write(
                    checkout.join("src/parse_duration.rs"),
                    "pub fn parse() {}\n",
                )
                .unwrap();
                Turn::Linger(json!({ "summary": "Add parse_duration." }), held.clone())
            } else {
                Turn::Report(json!({ "summary": "Add parse_duration." }))
            }
        }),
        pid_file.clone(),
    )
    .await;
    let key = key_that_looks_for(dir.path(), &pid_file, &marker);
    let (answer, refused) = w.start(brief(json!({})), key).await;
    assert!(!refused, "{answer}");
    let task = answer["task"].as_str().expect("a started task").to_owned();
    // The turn stays open while the checks wait for it, and the process it left behind is running meanwhile.
    w.until_state(&task, "verifying").await;
    let pid = crate::testing::sleeper_pid(&pid_file).await;
    assert!(
        crate::testing::process_alive(pid),
        "the process the worker left behind should run during its turn"
    );
    release.notify_one();
    // The probe creates the marker before it writes its answer, so the answer is what is waited for, not the file.
    w.until("the checks ran", |w| {
        std::fs::read_to_string(&marker).is_ok_and(|text| !text.trim().is_empty())
            || settled(&w.task(&task).state)
    })
    .await;
    let seen = std::fs::read_to_string(&marker).unwrap_or_default();
    let evidence = w.core.store.crew_evidence(&task).unwrap_or_default();
    assert_eq!(
        seen.trim(),
        "gone",
        "the check saw the worker's process as {:?}; the task is {:?}; the evidence is {:?}; the worker was told {:?}",
        seen.trim(),
        w.task(&task),
        evidence
            .iter()
            .map(|e| (e.check.clone(), e.command.clone(), e.outcome))
            .collect::<Vec<_>>(),
        w.sent_to(&w.worker(&task))
    );
    assert!(
        !crate::testing::process_alive(pid),
        "the process the worker left behind outlived its turn"
    );
    // Nothing else was wrong with the work: the checks passed, so the task finished rather than retrying.
    w.until_state(&task, "passed").await;
    // The turn's process owners go first, so the test's folder is not left behind holding their files.
    w.leftovers.lock().unwrap().clear();
    for gone in [
        &pid_file,
        &marker,
        &dir.path().join("probe.cmd"),
        &dir.path().join("probe.sh"),
    ] {
        let _ = std::fs::remove_file(gone);
    }
}

/// Whether a task has ended, so a check that never ran cannot hide behind a wait for one that did.
fn settled(state: &str) -> bool {
    matches!(
        state,
        "passed" | "failed" | "stopped" | "cancelled" | "needs_person"
    )
}

/// A queued message starts the next run on a worker's thread before the first run's end is handled, so that end must end
/// its own run's processes only: the second run's process, tracked under the same thread, survives it.
#[cfg(unix)]
#[tokio::test]
async fn the_end_of_one_run_leaves_the_next_run_on_the_same_thread_alone() {
    let dir = crate::testing::TempDir::new();
    let (first_pid, second_pid) = (dir.path().join("first.pid"), dir.path().join("second.pid"));
    let (first, second) = (leftover_process(&first_pid), leftover_process(&second_pid));
    crate::crew::worker_process::track("thread-1", "run-1", true, first.tree());
    crate::crew::worker_process::track("thread-1", "run-2", true, second.tree());
    let (first_at, second_at) = (
        crate::testing::sleeper_pid(&first_pid).await,
        crate::testing::sleeper_pid(&second_pid).await,
    );

    crate::crew::worker_process::kill_left_behind("thread-1", "run-1");
    wait_until(|| !crate::testing::process_alive(first_at)).await;
    assert!(
        crate::testing::process_alive(second_at),
        "the end of run-1 reached run-2's process"
    );

    crate::crew::worker_process::kill_left_behind("thread-1", "run-2");
    wait_until(|| !crate::testing::process_alive(second_at)).await;
    drop((first, second));
}

/// A run of a thread that is not a Crew worker's is never recorded, so its end kills nothing.
#[cfg(unix)]
#[tokio::test]
async fn a_run_that_is_not_a_crew_workers_is_never_killed() {
    let dir = crate::testing::TempDir::new();
    let pid_file = dir.path().join("person.pid");
    let process = leftover_process(&pid_file);
    crate::crew::worker_process::track("thread-person", "run-1", false, process.tree());
    assert_eq!(
        std::sync::Arc::weak_count(&process.tree()),
        0,
        "a person's thread is never recorded"
    );
    let pid = crate::testing::sleeper_pid(&pid_file).await;
    crate::crew::worker_process::kill_left_behind("thread-person", "run-1");
    tokio::task::yield_now().await;
    assert!(
        crate::testing::process_alive(pid),
        "a person's thread keeps its processes"
    );
    drop(process);
}

#[cfg(unix)]
/// Waits up to ten seconds for `done`, so a kill that is slow to land does not fail a test that only needs it to land.
async fn wait_until(done: impl Fn() -> bool) {
    for _ in 0..100 {
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the process was still running after ten seconds");
}
