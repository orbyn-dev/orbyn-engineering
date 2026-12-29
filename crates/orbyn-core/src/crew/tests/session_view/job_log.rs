//! Job-log tail read: only recorded job paths, a bounded tail, cursor growth, redaction,
//! unavailable/missing/symlink logs and the selected thread's known-worker scope.

use std::io::Write;

use orbyn_contracts::AgUiEvent;
use serde_json::json;

use super::super::replay::{arc, board, claim_step, lighthouse};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::support::harness::{Turn, World, brief, key};
use crate::error::CoreError;

const SECRET: &str = "sk-abcdefghijklmnopqrstuvwxyz012345";

fn append(w: &World, thread: &str, event: &AgUiEvent) {
    w.core.store.append_thread_event(thread, event).unwrap();
}

fn started(w: &World, thread: &str, task_id: &str) {
    append(
        w,
        thread,
        &AgUiEvent::Custom {
            name: "background.task.started".into(),
            value: json!({ "taskId": task_id, "kind": "shell", "command": "cargo test", "stoppable": true }),
        },
    );
}

fn progress(w: &World, thread: &str, task_id: &str, log: &std::path::Path) {
    append(
        w,
        thread,
        &AgUiEvent::Custom {
            name: "background.task.progress".into(),
            value: json!({ "taskId": task_id, "logPath": log.to_string_lossy(), "outputTail": "preview" }),
        },
    );
}

fn ended(w: &World, thread: &str, task_id: &str) {
    append(
        w,
        thread,
        &AgUiEvent::Custom {
            name: "background.task.ended".into(),
            value: json!({ "taskId": task_id, "state": "finished", "exitCode": 0, "endedAt": "2026-12-17T00:00:00Z" }),
        },
    );
}

pub(super) fn worker_thread(w: &World, title: &str) -> String {
    let parent = w.core.store.thread(&w.lead).unwrap();
    w.core
        .store
        .create_thread(crate::store::NewThread {
            project_id: parent.project_id,
            title: title.to_owned(),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id
}

#[tokio::test]
async fn the_tail_reads_only_the_recorded_redacted_log_and_grows_with_the_cursor() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("job.log");
    std::fs::write(&log, format!("first line\n{SECRET}\n")).unwrap();
    started(&w, &w.lead, "job-1");
    progress(&w, &w.lead, "job-1", &log);

    let first = w.core.crew_thread_job_log(&w.lead, "job-1", None).unwrap();
    assert!(first.available && !first.ended && !first.truncated);
    assert!(first.text.starts_with("first line\n"));
    assert!(first.text.contains("[redacted]"), "secrets are redacted");
    assert!(
        !first.text.contains(SECRET),
        "the raw secret never comes back"
    );
    assert_eq!(
        first.next_cursor,
        std::fs::metadata(&log).unwrap().len(),
        "the cursor starts at the raw end of the file"
    );

    // Appending grows the log; the cursor returns only what came after it.
    let delta = "second line\n";
    std::fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(delta.as_bytes())
        .unwrap();
    let second = w
        .core
        .crew_thread_job_log(&w.lead, "job-1", Some(first.next_cursor))
        .unwrap();
    assert_eq!(second.text, delta);
    assert_eq!(second.next_cursor, first.next_cursor + delta.len() as u64);
    assert!(second.available && !second.ended && !second.truncated);

    // Polling at the same cursor is an empty delta, not a repeated tail.
    let idle = w
        .core
        .crew_thread_job_log(&w.lead, "job-1", Some(second.next_cursor))
        .unwrap();
    assert_eq!(
        (idle.text.as_str(), idle.next_cursor, idle.truncated),
        ("", second.next_cursor, false)
    );

    // `ended` comes from the recorded end event, independent of log content.
    ended(&w, &w.lead, "job-1");
    let after = w
        .core
        .crew_thread_job_log(&w.lead, "job-1", Some(second.next_cursor))
        .unwrap();
    assert!(after.ended && after.available);
    assert_eq!(after.text, "");
}

#[tokio::test]
async fn a_large_log_returns_its_last_64_kib_and_the_cursor_never_splits_a_character() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("large.log");
    // 30,000 three-byte characters: the 64 KiB window starts inside a character.
    std::fs::write(&log, "€".repeat(30_000)).unwrap();
    started(&w, &w.lead, "job-large");
    progress(&w, &w.lead, "job-large", &log);

    let first = w
        .core
        .crew_thread_job_log(&w.lead, "job-large", None)
        .unwrap();
    assert!(first.available && first.truncated && !first.ended);
    assert!(
        first.text.chars().all(|ch| ch == '€'),
        "the window head skips the broken bytes instead of showing U+FFFD"
    );
    assert_eq!(
        first.text.len(),
        65_535,
        "a whole number of 3-byte characters"
    );
    assert_eq!(first.next_cursor, 90_000);

    // An incomplete trailing character is held back until the rest arrives.
    let append_bytes = |bytes: &[u8]| {
        let mut file = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        file.write_all(bytes).unwrap();
    };
    append_bytes(&[0xE2]);
    let half = w
        .core
        .crew_thread_job_log(&w.lead, "job-large", Some(first.next_cursor))
        .unwrap();
    assert_eq!(half.text, "", "an incomplete character is not decoded yet");
    assert_eq!(half.next_cursor, first.next_cursor);
    assert!(!half.truncated);
    append_bytes(&[0x82, 0xAC]);
    let whole = w
        .core
        .crew_thread_job_log(&w.lead, "job-large", Some(half.next_cursor))
        .unwrap();
    assert_eq!(whole.text, "€");
    assert_eq!(whole.next_cursor, first.next_cursor + 3);

    let size = std::fs::metadata(&log).unwrap().len();
    assert_eq!(size, 90_003);
    let behind = w
        .core
        .crew_thread_job_log(&w.lead, "job-large", Some(0))
        .unwrap();
    assert!(behind.truncated, "bytes before the window were skipped");
    let near = w
        .core
        .crew_thread_job_log(&w.lead, "job-large", Some(size - 9))
        .unwrap();
    assert_eq!((near.text.as_str(), near.truncated), ("€€€", false));
    let huge = w
        .core
        .crew_thread_job_log(&w.lead, "job-large", Some(u64::MAX))
        .unwrap();
    assert!(
        huge.truncated,
        "an impossible cursor is a first poll of the tail"
    );
    assert_eq!(huge.next_cursor, size);

    // A first poll of a small log skips nothing, so it is not truncated.
    let small = dir.path().join("small.log");
    std::fs::write(&small, "ok\n").unwrap();
    started(&w, &w.lead, "job-small");
    progress(&w, &w.lead, "job-small", &small);
    let fresh = w
        .core
        .crew_thread_job_log(&w.lead, "job-small", Some(1_000_000))
        .unwrap();
    assert_eq!((fresh.text.as_str(), fresh.truncated), ("ok\n", false));
    assert_eq!(fresh.next_cursor, 3);
}

#[tokio::test]
async fn missing_symlink_directory_and_unrecorded_paths_are_unavailable() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let dir = crate::testing::TempDir::new();

    // A job that never recorded a log path: known and ended, but no log to tail.
    started(&w, &w.lead, "job-no-log");
    ended(&w, &w.lead, "job-no-log");
    let none = w
        .core
        .crew_thread_job_log(&w.lead, "job-no-log", None)
        .unwrap();
    assert!(!none.available && none.ended && !none.truncated);
    assert_eq!((none.text.as_str(), none.next_cursor), ("", 0));

    // A recorded path whose file expired is unavailable, still honestly ended.
    started(&w, &w.lead, "job-missing");
    progress(&w, &w.lead, "job-missing", &dir.path().join("expired.log"));
    ended(&w, &w.lead, "job-missing");
    let missing = w
        .core
        .crew_thread_job_log(&w.lead, "job-missing", None)
        .unwrap();
    assert!(!missing.available && missing.ended);
    assert_eq!((missing.text.as_str(), missing.next_cursor), ("", 0));

    // A directory is not a regular log file.
    let dir_path = dir.path().join("not-a-log");
    std::fs::create_dir_all(&dir_path).unwrap();
    started(&w, &w.lead, "job-dir");
    progress(&w, &w.lead, "job-dir", &dir_path);
    let not_regular = w
        .core
        .crew_thread_job_log(&w.lead, "job-dir", None)
        .unwrap();
    assert!(!not_regular.available && !not_regular.ended);

    // A symlink can point anywhere: it is refused, never followed, and its target never leaks.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = dir.path().join("secret-target.log");
        std::fs::write(&target, format!("target {SECRET}\n")).unwrap();
        let link = dir.path().join("link.log");
        symlink(&target, &link).unwrap();
        started(&w, &w.lead, "job-link");
        progress(&w, &w.lead, "job-link", &link);
        ended(&w, &w.lead, "job-link");
        let linked = w
            .core
            .crew_thread_job_log(&w.lead, "job-link", None)
            .unwrap();
        assert!(!linked.available && linked.ended);
        assert_eq!(linked.text, "");
        assert!(!format!("{linked:?}").contains(SECRET));
    }
}

#[tokio::test]
async fn jobs_are_scoped_to_the_selected_thread_and_its_known_worker_threads() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let dir = crate::testing::TempDir::new();
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    // Link a worker thread through a goal attempt's run so the session view knows it.
    let worker = worker_thread(&w, "worker-job");
    let s = crate::crew::tests::fake::stamper();
    let draft = s
        .brief(&brief(json!({ "outcome": "Own the job." })))
        .unwrap();
    let answer_key = s.answer_key(&key(), &draft.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&draft, &answer_key, &crate::util::new_id())
        .unwrap();
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core.store.add_crew_run(&task.id, &w.lead, "U2").unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &cwd, None)
        .unwrap();
    claim_step(&w, &goal.id, "T-controls", &task.id).unwrap();

    let worker_log = dir.path().join("worker.log");
    std::fs::write(&worker_log, "worker log\n").unwrap();
    started(&w, &worker, "job-worker");
    progress(&w, &worker, "job-worker", &worker_log);
    ended(&w, &worker, "job-worker");
    let from_lead = w
        .core
        .crew_thread_job_log(&w.lead, "job-worker", None)
        .unwrap();
    assert!(from_lead.available && from_lead.ended);
    assert_eq!(from_lead.text, "worker log\n");
    let from_worker = w
        .core
        .crew_thread_job_log(&worker, "job-worker", None)
        .unwrap();
    assert!(from_worker.available && from_worker.ended);

    // An unrelated thread's job is not a job of the selected thread: not found, not read.
    let other = worker_thread(&w, "unrelated-worker");
    let other_log = dir.path().join("other.log");
    std::fs::write(&other_log, format!("other {SECRET}\n")).unwrap();
    started(&w, &other, "job-other");
    progress(&w, &other, "job-other", &other_log);
    ended(&w, &other, "job-other");
    assert!(matches!(
        w.core.crew_thread_job_log(&w.lead, "job-other", None),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core.crew_thread_job_log(&w.lead, "job-unknown", None),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core
            .crew_thread_job_log("thread-nope", "job-worker", None),
        Err(CoreError::NotFound(_))
    ));
    let own = w
        .core
        .crew_thread_job_log(&other, "job-other", None)
        .unwrap();
    assert!(own.available && own.ended);
    assert!(own.text.contains("[redacted]"));
    assert!(!own.text.contains(SECRET));
}
