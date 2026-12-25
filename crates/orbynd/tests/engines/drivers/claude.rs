use std::time::Duration;

use serde_json::{Value, json};

#[cfg(unix)]
use super::assert_all_dead;
use super::support::{self, Options, Service, TempDir, setup, text_of, types_of};
use super::{engine_started, pid_env};

#[tokio::test]
async fn claude_stream_maps_to_events() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service.admit(&thread, "say hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "hello from claude");
    assert!(
        types_of(&events)
            .iter()
            .any(|t| t == "REASONING_MESSAGE_CONTENT")
    );
}

#[tokio::test]
async fn plans_reach_the_log_as_steps_and_a_proposed_plan() {
    for (engine, step) in [("claude", "do it"), ("codex", "do it")] {
        let dir = TempDir::new();
        let (service, thread) = setup(&dir, Options::default(), engine).await;
        service.admit(&thread, "[plan-item]").await;
        assert_eq!(service.finished(&thread).await, "completed");
        let events = service.all_events(&thread).await;
        let plan = events
            .iter()
            .find(|event| event["event"]["activityType"] == "plan")
            .unwrap_or_else(|| panic!("{engine}: no plan activity"));
        assert_eq!(plan["event"]["content"]["steps"][0]["title"], step);
        assert_eq!(
            plan["event"]["content"]["steps"][0]["status"],
            "in_progress"
        );
        assert!(
            text_of(&events).contains("<proposed_plan>\n# Ship\n1. a\n</proposed_plan>"),
            "{engine}: {}",
            text_of(&events)
        );
    }
}

#[tokio::test]
async fn claude_permission_goes_through_mcp_approve() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    assert_eq!(approval["kind"], "command");
    assert_eq!(approval["summary"], "Run ls");
    service.decide(approval["id"].as_str().unwrap(), true).await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "permission allow");
    let result = events
        .iter()
        .find(|event| event["event"]["type"] == "TOOL_CALL_RESULT")
        .unwrap();
    assert_eq!(result["event"]["content"], "tool allow");
}

#[tokio::test]
async fn claude_denial_reaches_the_engine() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    service
        .decide(approval["id"].as_str().unwrap(), false)
        .await;
    service.finished(&thread).await;
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "permission deny"
    );
}

#[tokio::test]
async fn claude_exit_during_approval_fails_and_expires() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[crash-in-approval]").await;
    let approval = service.pending().await;
    assert_eq!(service.finished(&thread).await, "failed");
    let (status, body) = service.decide(approval["id"].as_str().unwrap(), true).await;
    assert_eq!(status, 409);
    assert_eq!(body["detail"]["state"], "expired");
}

#[tokio::test]
async fn claude_error_result_fails_the_run() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "claude").await;
    service.admit(&thread, "[fail]").await;
    assert_eq!(service.finished(&thread).await, "failed");
    let events = service.all_events(&thread).await;
    assert_eq!(events.last().unwrap()["event"]["message"], "fake failure");
}

#[tokio::test]
async fn claude_cancel_closes_the_process() {
    let dir = TempDir::new();
    let (pids, options) = pid_env(&dir);
    let (service, thread) = setup(&dir, options, "claude").await;
    let run = service.admit(&thread, "[hang]").await;
    engine_started(&pids).await;
    service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(service.finished(&thread).await, "cancelled");
    #[cfg(unix)]
    assert_all_dead(&pids).await;
    drop(pids);
}

/// The documented run command line, read from the fake's launch record: a run passes the flags
/// a turn, an approval and a model choice rely on, in order, and never `--bare` or `--plugin-dir`.
/// This is the only owner of that contract since wave 4 pruned the unit test that pinned it for one
/// spec. Session flags (`--resume`, `--session-id`) are pinned by the session tests, not here.
#[tokio::test]
async fn a_claude_run_launches_with_the_documented_flags_and_never_bare() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "claude").await;
    // A chosen model must reach the CLI's own flag, not just the thread's stored preference.
    let (code, body) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "say hi", "model": "fable" }),
        )
        .await;
    assert_eq!(code, 202, "{body}");
    assert_eq!(service.finished(&thread).await, "completed");

    let launches: Vec<Value> = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let run = launches
        .iter()
        .find(|entry| {
            entry["mode"] == "claude"
                && entry["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|arg| arg == "--permission-prompt-tool"))
        })
        .unwrap_or_else(|| panic!("the run's launch was not recorded: {launches:?}"));
    let args: Vec<&str> = run["args"]
        .as_array()
        .expect("args are recorded as an array")
        .iter()
        .map(|arg| arg.as_str().expect("argv entries are strings"))
        .collect();

    // The flags a turn, an approval and a resumed session rely on, in the order they are passed.
    let order = [
        "-p",
        "--output-format",
        "--input-format",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--permission-mode",
        "--mcp-config",
        "--permission-prompt-tool",
        "--model",
        "--settings",
    ];
    let position = |flag: &str| {
        args.iter()
            .position(|arg| *arg == flag)
            .unwrap_or_else(|| panic!("{flag} is missing from {args:?}"))
    };
    let mut last = 0;
    for flag in order {
        let at = position(flag);
        assert!(at >= last, "{flag} is out of order in {args:?}");
        last = at;
    }
    let value = |flag: &str| args[position(flag) + 1];
    assert_eq!(value("--output-format"), "stream-json");
    assert_eq!(value("--input-format"), "stream-json");
    assert_eq!(value("--permission-mode"), "default");
    assert_eq!(
        value("--permission-prompt-tool"),
        "mcp__orbyn_engineering__approve"
    );
    assert_eq!(value("--model"), "fable");
    for (flag, filename) in [
        ("--mcp-config", "mcp.json"),
        ("--settings", "settings.json"),
    ] {
        let path = std::path::Path::new(value(flag));
        assert!(
            path.is_absolute(),
            "{flag} is not an absolute path: {args:?}"
        );
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some(filename),
            "{flag} points elsewhere: {args:?}"
        );
    }
    assert!(
        !args
            .iter()
            .any(|arg| *arg == "--bare" || *arg == "--plugin-dir"),
        "the run took a flag it must never take: {args:?}"
    );
}

/// Claude run launches so far, leaving out capability probes.
fn claude_run_launches(file: &std::path::Path) -> usize {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| {
            entry["mode"] == "claude"
                && entry["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|arg| arg == "--permission-prompt-tool"))
        })
        .count()
}

async fn claude_launches_reach(file: &std::path::Path, wanted: usize) {
    support::poll_until(Duration::from_secs(10), || async {
        (claude_run_launches(file) >= wanted).then_some(())
    })
    .await
    .unwrap_or_else(|| panic!("{} launches, wanted {wanted}", claude_run_launches(file)));
}

/// What the run's own child saw as `CLAUDE_CODE_ENABLE_TODO_TOOLS`, for a service started
/// with `extra` in its environment. The capability probe and the one-shot title call are
/// Claude launches too; the opt-in belongs to runs alone, so they are checked as well.
async fn task_tools_seen_by_a_run(extra: &[(&str, &str)]) -> Value {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let mut env = vec![(
        "ORBYN_FAKE_LAUNCH_FILE".to_owned(),
        file.to_string_lossy().into_owned(),
    )];
    env.extend(
        extra
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    let options = Options {
        env,
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "claude").await;
    service.admit(&thread, "say hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let launches: Vec<Value> = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| entry["mode"] == "claude")
        .collect();
    let (runs, others): (Vec<&Value>, Vec<&Value>) = launches.iter().partition(|entry| {
        entry["args"]
            .as_array()
            .is_some_and(|args| args.iter().any(|arg| arg == "--permission-prompt-tool"))
    });
    assert_eq!(runs.len(), 1, "{launches:?}");
    assert!(!others.is_empty(), "{launches:?}");
    for entry in others {
        assert_ne!(
            entry["task_tools"], "1",
            "a non-run launch took the driver's opt-in: {entry}"
        );
    }
    runs[0]["task_tools"].clone()
}

/// Off unless a person turns it on: Orbyn sets no task-tool flag by default.
#[tokio::test]
async fn a_claude_run_sets_no_task_tools_flag_by_default() {
    assert_eq!(task_tools_seen_by_a_run(&[]).await, Value::Null);
}

/// A person's `ORBYN_CLAUDE_TASK_TOOLS=1` on the service makes its unconfined runs ask
/// the CLI for the modern task tools the plan row projects.
#[tokio::test]
async fn a_persons_opt_in_makes_a_claude_run_carry_the_task_tools_flag() {
    let seen = task_tools_seen_by_a_run(&[("ORBYN_CLAUDE_TASK_TOOLS", "1")]).await;
    assert_eq!(seen, "1");
}

/// A value the person already set for the CLI wins, `0` included, even with the opt-in.
#[tokio::test]
async fn a_persons_own_task_tools_value_is_never_overridden() {
    let seen = task_tools_seen_by_a_run(&[
        ("ORBYN_CLAUDE_TASK_TOOLS", "1"),
        ("CLAUDE_CODE_ENABLE_TODO_TOOLS", "0"),
    ])
    .await;
    assert_eq!(seen, "0");
}

/// The thread's events through the end of its `runs`th run.
async fn events_through(service: &Service, thread: &str, runs: usize) -> Vec<Value> {
    let ended = std::cell::Cell::new(0);
    service
        .events_until(thread, None, |event| {
            if matches!(
                event["event"]["type"].as_str(),
                Some("RUN_FINISHED" | "RUN_ERROR")
            ) {
                ended.set(ended.get() + 1);
            }
            ended.get() >= runs
        })
        .await
}

fn warm_adoptions(events: &[Value]) -> usize {
    events
        .iter()
        .filter(|event| event["event"]["name"] == "engine.warm")
        .count()
}

#[tokio::test]
async fn the_next_claude_turn_adopts_a_process_started_for_it_only_when_inputs_match() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "claude").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    let started = std::time::SystemTime::now();
    let response = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "warm_next_turn": true } }))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    service.admit(&thread, "say hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    // The completed turn starts the next one's process, which waits unprompted.
    claude_launches_reach(&file, 2).await;
    // The waiting process's token file is under the runs folder, where the confined
    // worker profile denies other runs, and in no shared temporary folder.
    let waiting: Vec<_> = std::fs::read_dir(dir.path().join("data").join("runs"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("warm-"))
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("mcp.json")).ok())
        .collect();
    assert!(
        waiting.iter().any(|text| text.contains("/mcp/")),
        "no warm token file under runs: {waiting:?}"
    );
    for entry in std::fs::read_dir(std::env::temp_dir()).unwrap().flatten() {
        // Only folders made by this test: older ones are left by earlier builds.
        let fresh = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|time| time >= started);
        if fresh
            && entry
                .file_name()
                .to_string_lossy()
                .starts_with("orbyn-probe-")
        {
            let text = std::fs::read_to_string(entry.path().join("mcp.json")).unwrap_or_default();
            assert!(!text.contains("/mcp/"), "token in {:?}", entry.path());
        }
    }
    service.admit(&thread, "say hi again").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = events_through(&service, &thread, 2).await;
    assert_eq!(warm_adoptions(&events), 1);
    assert_eq!(text_of(&events), "hello from claudehello from claude");
    // The adopted turn launched nothing of its own; its end starts another.
    claude_launches_reach(&file, 3).await;
    assert_eq!(claude_run_launches(&file), 3);

    // A changed mode is a different launch: the waiting process is not used.
    let (status, _) = service
        .patch(&thread, json!({ "permission_mode": "full_access" }))
        .await;
    assert_eq!(status, 200);
    service.admit(&thread, "and again").await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        warm_adoptions(&events_through(&service, &thread, 3).await),
        1
    );
    claude_launches_reach(&file, 5).await;

    // A changed checkout also invalidates an idle process even with the same permissions.
    let checkout = dir.path().join("library/repo/project");
    support::run_git(&checkout, &["checkout", "-q", "-b", "fresh-context"]);
    service.admit(&thread, "after changing branch").await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        warm_adoptions(&events_through(&service, &thread, 4).await),
        1
    );
    claude_launches_reach(&file, 7).await;
    assert!(service.launches().iter().any(|launch| {
        launch["mode"] == "claude-context"
            && launch["args"][0]
                .as_str()
                .is_some_and(|ctx| ctx.contains("on fresh-context"))
    }));
}
