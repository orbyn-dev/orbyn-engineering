//! Recovery after the fake engine loses or refuses a session.

use super::{Options, Service, TempDir, engines, json, launches, setup};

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
    let mode = if claude {
        "claude-prompt"
    } else {
        "codex-thread"
    };
    let prompts = launches(&launch_file, mode);
    assert!(prompts.last().unwrap().contains("heron"), "{prompts:?}");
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
