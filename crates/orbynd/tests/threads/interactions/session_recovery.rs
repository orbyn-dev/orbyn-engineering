//! Recovery after the fake engine loses or refuses a session.

use super::{Options, Service, TempDir, engines, json, launches, setup};
use serde_json::Value;

async fn recovers(claude: bool) {
    let dir = TempDir::new();
    let launch_file = dir.path().join("l");
    let engine = if claude { "claude" } else { "codex" };
    let mut options = engines(claude, &launch_file);
    let (service, thread) = setup(&dir, options_clone(&options), engine).await;
    service.admit(&thread, "remember the word heron").await;
    assert_eq!(service.finished(&thread).await, "completed");
    service.stop().await;
    options
        .env
        .push(("ORBYN_FAKE_LOSE_SESSION".to_owned(), "1".to_owned()));
    let service = Service::start(&dir.path().join("data"), options);
    service.admit(&thread, "what was the word").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let lost = service
        .events_until(&thread, None, |event| {
            event["event"]["name"] == "engine.session_lost"
        })
        .await;
    assert!(!lost.is_empty());
    service.stop().await;
    if claude {
        assert_eq!(
            launches(&launch_file, "claude-prompt")
                .last()
                .map(String::as_str),
            Some("what was the word")
        );
        let contexts = launches(&launch_file, "claude-context");
        assert!(contexts.last().unwrap().contains("heron"), "{contexts:?}");
    } else {
        let prompts = launches(&launch_file, "codex-thread");
        assert!(prompts.last().unwrap().contains("heron"), "{prompts:?}");
    }
}

fn options_clone(options: &Options) -> Options {
    Options {
        env: options.env.clone(),
        args: options.args.clone(),
    }
}

#[tokio::test]
async fn a_lost_claude_session_restarts_fresh_with_the_handoff() {
    recovers(true).await;
}

#[tokio::test]
async fn a_lost_codex_session_restarts_fresh_with_the_handoff() {
    recovers(false).await;
}

#[tokio::test]
async fn a_busy_codex_session_recovers_only_after_explicit_choice() {
    let dir = TempDir::new();
    let log = dir.path().join("l");
    let mut options = engines(false, &log);
    let (service, thread) = setup(&dir, options_clone(&options), "codex").await;
    service.admit(&thread, "remember the word heron").await;
    assert_eq!(service.finished(&thread).await, "completed");
    service.stop().await;
    options
        .env
        .push(("ORBYN_FAKE_BUSY_SESSION".into(), "1".into()));
    let service = Service::start(&dir.path().join("data"), options);
    let failed = service.admit(&thread, "what was the word").await;
    assert_eq!(service.finished(&thread).await, "failed");
    let path = format!("/api/threads/{thread}/runs/{failed}/recover-session");
    let (status, retry) = service.send(&path, json!({"fresh": false})).await;
    assert_eq!(status, 202, "{retry}");
    assert_eq!(service.finished(&thread).await, "failed");
    let (status, _) = service.send(&path, json!({"fresh": true})).await;
    assert_ne!(
        status, 202,
        "the previous attempt cannot be submitted twice"
    );
    let retry_id = retry["id"].as_str().unwrap();
    let (status, recovered) = service
        .send(
            &format!("/api/threads/{thread}/runs/{retry_id}/recover-session"),
            json!({"fresh": true}),
        )
        .await;
    assert_eq!(status, 202, "{recovered}");
    assert_eq!(service.finished(&thread).await, "completed");
    let starts = launches(&log, "codex-thread");
    assert!(starts.last().unwrap().contains("heron"), "{starts:?}");
    assert!(
        !starts.last().unwrap().contains("what was the word"),
        "{starts:?}"
    );
    let turns = launches(&log, "codex-turn");
    assert_eq!(
        turns.len(),
        2,
        "only the first and recovered turns start: {turns:?}"
    );
    assert!(
        turns.last().unwrap().contains("what was the word"),
        "{turns:?}"
    );
    service.stop().await;
}

fn write_agent(dir: &TempDir, body: &str) -> std::path::PathBuf {
    let folder = dir.path().join("library/.claude/agents");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("context-auditor.md");
    std::fs::write(
        &path,
        format!("---\nname: context-auditor\ndescription: Reviews context\n---\n{body}\n"),
    )
    .unwrap();
    path
}

fn claude_runs(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| {
            entry["mode"] == "claude"
                && entry["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|arg| arg == "--permission-prompt-tool"))
        })
        .collect()
}

fn argument<'a>(launch: &'a Value, flag: &str) -> Option<&'a str> {
    let args = launch["args"].as_array()?;
    let at = args.iter().position(|arg| arg == flag)?;
    args.get(at + 1)?.as_str()
}

fn long_prompt() -> String {
    let tail = format!(
        "HANDOFF-END \"quoted\" \\ slash {}",
        "\u{1f600}".repeat(8_000)
    );
    format!("{}{tail}", "a".repeat(16_000 - tail.chars().count()))
}

fn prompt_file_under(root: &std::path::Path) -> bool {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy() == "append-system-prompt.txt")
            {
                return true;
            }
        }
    }
    false
}

/// A lost session's 16,000-character handoff stays out of the Windows command line,
/// reaches the engine through a private file with its Unicode intact, and is removed.
#[tokio::test]
async fn a_large_handoff_keeps_context_out_of_the_windows_command_line() {
    let dir = TempDir::new();
    let log = dir.path().join("l");
    let (service, thread) = setup(&dir, engines(true, &log), "claude").await;
    write_agent(&dir, &"x".repeat(9_300));
    service.admit(&thread, &long_prompt()).await;
    assert_eq!(service.finished(&thread).await, "completed");
    service.stop().await;

    let mut options = engines(true, &log);
    options
        .env
        .push(("ORBYN_FAKE_LOSE_SESSION".to_owned(), "1".to_owned()));
    let service = Service::start(&dir.path().join("data"), options);
    let short = "where did the handoff end";
    service.admit(&thread, short).await;
    assert_eq!(service.finished(&thread).await, "completed");

    let contexts = launches(&log, "claude-context");
    let context = contexts
        .last()
        .expect("the engine saw the recovered context");
    assert!(
        context.contains("HANDOFF-END \"quoted\" \\ slash \u{1f600}"),
        "{context:?}"
    );
    assert!(context.encode_utf16().count() > 22_000, "large context");
    assert_eq!(
        launches(&log, "claude-prompt").last().map(String::as_str),
        Some(short)
    );
    let runs = claude_runs(&log);
    assert!(
        runs.len() >= 3,
        "first turn, lost resume, recovered turn: {runs:?}"
    );
    assert!(argument(&runs[runs.len() - 2], "--resume").is_some());
    let recovered = runs.last().unwrap();
    assert!(
        argument(recovered, "--resume").is_none(),
        "the retry starts fresh"
    );
    let agents = argument(recovered, "--agents").expect("agents reach the CLI");
    assert!(agents.len() > 9_000, "the measured agent load");
    assert!(context.encode_utf16().count() + agents.encode_utf16().count() > 32_767);
    if cfg!(windows) {
        let file = argument(recovered, "--append-system-prompt-file").expect("context file flag");
        assert!(argument(recovered, "--append-system-prompt").is_none());
        assert!(!recovered["args"].to_string().contains("HANDOFF-END"));
        let path = std::path::Path::new(file);
        assert_eq!(
            path.parent()
                .unwrap()
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy(),
            "runs"
        );
        assert!(
            !path.exists() && !path.parent().unwrap().exists(),
            "the run's context file is cleaned up"
        );
    } else {
        let inline = argument(recovered, "--append-system-prompt").expect("inline context flag");
        assert_eq!(inline, context);
        assert!(argument(recovered, "--append-system-prompt-file").is_none());
    }
    assert!(!prompt_file_under(&dir.path().join("data")));
    service.stop().await;
}

/// Serialized agents past the Windows command line limit fail with an actionable
/// error that names no content; shortening them and retrying works. Elsewhere it runs.
#[tokio::test]
async fn overlong_claude_agent_definitions_report_a_windows_error_and_retry() {
    let dir = TempDir::new();
    let log = dir.path().join("l");
    let (service, thread) = setup(&dir, engines(true, &log), "claude").await;
    let agent = write_agent(&dir, &format!("AGENT-SECRET-MARKER {}", "x".repeat(40_000)));
    service.admit(&thread, "say hi").await;
    let state = service.finished(&thread).await;
    let runs = claude_runs(&log);
    if cfg!(windows) {
        assert_eq!(state, "failed");
        assert!(
            runs.is_empty(),
            "the overlong launch never starts: {runs:?}"
        );
        let events = serde_json::to_string(&service.all_events(&thread).await).unwrap();
        assert!(events.contains("32,767"), "{events}");
        assert!(events.contains("--agents"), "{events}");
        assert!(events.contains(".claude/agents"), "{events}");
        assert!(
            !events.contains("AGENT-SECRET-MARKER"),
            "content leaked: {events}"
        );
        assert!(!prompt_file_under(&dir.path().join("data")));
        std::fs::write(
            &agent,
            "---\nname: context-auditor\ndescription: Reviews context\n---\nshort\n",
        )
        .unwrap();
        service.admit(&thread, "say hi").await;
        assert_eq!(service.finished(&thread).await, "completed");
        assert_eq!(claude_runs(&log).len(), 1, "the retry launches once");
    } else {
        assert_eq!(state, "completed");
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert!(argument(run, "--append-system-prompt").is_some());
        assert!(argument(run, "--append-system-prompt-file").is_none());
        assert!(
            argument(run, "--agents").is_some_and(|agents| agents.contains("AGENT-SECRET-MARKER"))
        );
    }
    service.stop().await;
}
