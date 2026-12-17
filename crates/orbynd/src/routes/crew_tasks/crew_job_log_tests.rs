//! Live job-log tail route: Local, recorded-path only, bounded tail with cursor, redaction,
//! honest unavailable states, and a 404 for another thread's job.

use std::io::Write;
use std::path::PathBuf;

use orbyn_contracts::AgUiEvent;
use orbyn_core::crew::fixtures::{self, ThreadSeed};
use serde_json::{Value, json};

use super::fixture;

const SECRET: &str = "sk-abcdefghijklmnopqrstuvwxyz012345";

struct Served {
    inner: fixture::Served,
    lead: String,
    other: String,
    dir: PathBuf,
}

async fn serve(remote: bool) -> Served {
    let inner = fixture::serve_crew_with("orbynd-job-log", true, remote, fixture::default_access());
    let repo = inner.dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let project = fixtures::add_project(&inner.core, repo.to_str().unwrap());
    let cwd = repo.to_string_lossy().into_owned();
    let lead = fixtures::thread(
        &inner.core,
        ThreadSeed::new(&project, "Team", "codex", &cwd),
    )
    .id;
    let other = fixtures::thread(
        &inner.core,
        ThreadSeed::new(&project, "Other", "codex", &cwd),
    )
    .id;
    let dir = inner.dir.join("logs");
    std::fs::create_dir_all(&dir).unwrap();
    Served {
        inner,
        lead,
        other,
        dir,
    }
}

fn append(app: &Served, thread: &str, name: &str, value: Value) {
    app.inner
        .core
        .store
        .append_thread_event(
            thread,
            &AgUiEvent::Custom {
                name: name.to_owned(),
                value,
            },
        )
        .unwrap();
}

fn record(app: &Served, thread: &str, job: &str, log: Option<&PathBuf>) {
    append(
        app,
        thread,
        "background.task.started",
        json!({ "taskId": job, "kind": "shell", "command": "cargo test", "stoppable": true }),
    );
    if let Some(log) = log {
        append(
            app,
            thread,
            "background.task.progress",
            json!({ "taskId": job, "logPath": log.to_string_lossy(), "outputTail": "preview" }),
        );
    }
}

fn end(app: &Served, thread: &str, job: &str) {
    append(
        app,
        thread,
        "background.task.ended",
        json!({ "taskId": job, "state": "finished", "exitCode": 0, "endedAt": "2026-12-17T00:00:00Z" }),
    );
}

impl Served {
    async fn get(&self, path: &str) -> (u16, Value) {
        self.inner
            .call_as("GET", path, None, Some("token"), None)
            .await
    }

    async fn log(&self, thread: &str, job: &str, query: &str) -> (u16, Value) {
        self.get(&format!("/api/crew/threads/{thread}/jobs/{job}/log{query}"))
            .await
    }
}

#[tokio::test]
async fn the_job_log_route_tails_grows_redacts_and_truncates_for_a_local_reader() {
    let app = serve(false).await;
    let log = app.dir.join("job-1.log");
    std::fs::write(&log, format!("first\n{SECRET}\n")).unwrap();
    record(&app, &app.lead, "job-1", Some(&log));
    let path = format!("/api/crew/threads/{}/jobs/job-1/log", app.lead);

    // Local: the service token alone opens the read; no person key is needed.
    let (status, first) = app.get(&path).await;
    assert_eq!(status, 200, "{first}");
    let fields = first.as_object().unwrap();
    assert_eq!(
        fields.len(),
        5,
        "only the contracted fields come back: {first}"
    );
    assert_eq!(fields["available"], true);
    assert_eq!(fields["ended"], false);
    assert_eq!(fields["truncated"], false);
    assert!(first["text"].as_str().unwrap().starts_with("first\n"));
    assert!(first["text"].as_str().unwrap().contains("[redacted]"));
    assert!(
        !first.to_string().contains(SECRET),
        "no raw secret and no path"
    );
    assert!(
        !first.to_string().contains("job-1.log"),
        "the log path is never echoed"
    );
    let cursor = first["next_cursor"].as_u64().unwrap();
    assert_eq!(cursor, std::fs::metadata(&log).unwrap().len());

    // Growing: the cursor returns only what was appended after it.
    let delta = "second\n";
    std::fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(delta.as_bytes())
        .unwrap();
    let (status, second) = app
        .log(&app.lead, "job-1", &format!("?cursor={cursor}"))
        .await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(second["text"], delta);
    assert_eq!(
        second["next_cursor"].as_u64().unwrap(),
        cursor + delta.len() as u64
    );
    assert_eq!(
        (second["truncated"].clone(), second["ended"].clone()),
        (json!(false), json!(false))
    );
    let next = second["next_cursor"].as_u64().unwrap();

    // Ended comes from the recorded end event.
    end(&app, &app.lead, "job-1");
    let (status, ended) = app
        .log(&app.lead, "job-1", &format!("?cursor={next}"))
        .await;
    assert_eq!(status, 200, "{ended}");
    assert_eq!(
        (ended["ended"].clone(), ended["available"].clone()),
        (json!(true), json!(true))
    );
    assert_eq!(ended["text"], "");

    // Invalid, negative and overflowing cursors are first polls, never errors.
    let whole = format!("first\n{SECRET}\nsecond\n");
    for query in [
        "?cursor=abc",
        "?cursor=-5",
        "?cursor=999999999999999999999999999999",
    ] {
        let (status, body) = app.log(&app.lead, "job-1", query).await;
        assert_eq!(status, 200, "{query}: {body}");
        assert_eq!(
            body["truncated"], false,
            "{query}: a small log skips nothing"
        );
        assert_eq!(body["next_cursor"].as_u64().unwrap(), whole.len() as u64);
        assert!(
            body["text"].as_str().unwrap().contains("[redacted]"),
            "{query}"
        );
        assert!(!body.to_string().contains(SECRET), "{query}");
    }

    // A large log: the first poll is its last 64 KiB, and stale cursors say they skipped bytes.
    let mut large = vec![b'X'; 70_000];
    large.extend_from_slice(b"END");
    std::fs::write(&log, &large).unwrap();
    let size = large.len() as u64;
    let window_start = size - 65_536;
    let (status, tail) = app.log(&app.lead, "job-1", "").await;
    assert_eq!(status, 200, "{tail}");
    assert_eq!(tail["truncated"], true);
    assert_eq!(tail["text"].as_str().unwrap().len(), 65_536);
    assert!(tail["text"].as_str().unwrap().ends_with("END"));
    assert_eq!(tail["next_cursor"].as_u64().unwrap(), size);
    for query in [
        format!("?cursor={window_start}"),
        format!("?cursor={}", size - 65_536 - 1),
        "?cursor=abc".to_owned(),
        "?cursor=-1".to_owned(),
        "?cursor=999999999999999999999999999999".to_owned(),
        format!("?cursor={}", u64::MAX),
    ] {
        let (status, body) = app.log(&app.lead, "job-1", &query).await;
        assert_eq!(status, 200, "{query}: {body}");
        let expected = query == format!("?cursor={window_start}");
        assert_eq!(body["truncated"], !expected, "{query}");
        assert_eq!(body["available"], true, "{query}");
    }
    let (status, body) = app
        .log(&app.lead, "job-1", &format!("?cursor={}", size - 9))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["text"], "XXXXXXEND");
}

#[tokio::test]
async fn unavailable_states_are_honest_and_symlinks_are_never_followed() {
    let app = serve(false).await;

    // No recorded log path: the job is known and ended, the log is honestly unavailable.
    record(&app, &app.lead, "job-no-log", None);
    end(&app, &app.lead, "job-no-log");
    let (status, none) = app.log(&app.lead, "job-no-log", "").await;
    assert_eq!(status, 200, "{none}");
    assert_eq!(
        (
            none["available"].clone(),
            none["ended"].clone(),
            none["truncated"].clone(),
            none["text"].clone(),
            none["next_cursor"].clone(),
        ),
        (json!(false), json!(true), json!(false), json!(""), json!(0))
    );

    // The recording's file expired: known and ended, still unavailable.
    record(
        &app,
        &app.lead,
        "job-missing",
        Some(&app.dir.join("expired.log")),
    );
    end(&app, &app.lead, "job-missing");
    let (status, missing) = app.log(&app.lead, "job-missing", "").await;
    assert_eq!(status, 200, "{missing}");
    assert_eq!(missing["available"], false);
    assert_eq!(missing["ended"], true);
    assert_eq!(missing["text"], "");

    // A directory or symlink is not a regular log file; a symlink target is never read.
    record(&app, &app.lead, "job-dir", Some(&app.dir));
    let (status, dir) = app.log(&app.lead, "job-dir", "").await;
    assert_eq!(status, 200, "{dir}");
    assert_eq!(dir["available"], false);
    assert_eq!(dir["ended"], false);

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = app.dir.join("secret-target.log");
        std::fs::write(&target, format!("target {SECRET}\n")).unwrap();
        let link = app.dir.join("link.log");
        symlink(&target, &link).unwrap();
        record(&app, &app.lead, "job-link", Some(&link));
        end(&app, &app.lead, "job-link");
        let (status, linked) = app.log(&app.lead, "job-link", "").await;
        assert_eq!(status, 200, "{linked}");
        assert_eq!(linked["available"], false);
        assert_eq!(linked["ended"], true);
        assert_eq!(linked["text"], "");
        assert!(!linked.to_string().contains(SECRET));
        assert!(!linked.to_string().contains("secret-target"));
    }
}

#[tokio::test]
async fn another_threads_job_is_not_found_and_a_remote_viewer_can_read_locally() {
    let app = serve(false).await;
    let other_log = app.dir.join("other.log");
    std::fs::write(&other_log, format!("other {SECRET}\n")).unwrap();
    record(&app, &app.other, "job-other", Some(&other_log));
    end(&app, &app.other, "job-other");

    // The selected thread does not know the other thread's job: 404, never a path read.
    let (status, missing) = app.log(&app.lead, "job-other", "").await;
    assert_eq!(
        (status, missing["code"].as_str()),
        (404, Some("not_found")),
        "{missing}"
    );
    assert!(!missing.to_string().contains(SECRET));
    let (status, unknown) = app.log(&app.lead, "job-never-recorded", "").await;
    assert_eq!((status, unknown["code"].as_str()), (404, Some("not_found")));
    // On its own thread the job and its log are readable.
    let (status, own) = app.log(&app.other, "job-other", "").await;
    assert_eq!(status, 200, "{own}");
    assert_eq!(own["available"], true);
    assert!(own["text"].as_str().unwrap().contains("[redacted]"));

    // A remote viewer reads this Local route; it is not a Person write.
    let remote = serve(true).await;
    let remote_log = remote.dir.join("remote.log");
    std::fs::write(&remote_log, "remote line\n").unwrap();
    record(&remote, &remote.lead, "job-remote", Some(&remote_log));
    let (status, body) = remote.log(&remote.lead, "job-remote", "").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["available"], true);
    assert_eq!(body["text"], "remote line\n");

    // With Crew Preview off the route does not exist, like every other Crew route.
    let off = fixture::serve_crew_with(
        "orbynd-job-log-off",
        false,
        false,
        fixture::default_access(),
    );
    let (status, _) = off
        .call_as(
            "GET",
            &format!("/api/crew/threads/{}/jobs/job-remote/log", remote.lead),
            None,
            Some("token"),
            None,
        )
        .await;
    assert_eq!(status, 404);
}
