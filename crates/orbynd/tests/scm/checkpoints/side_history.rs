use super::{TempDir, json, options, run, seed, setup};

#[tokio::test]
async fn a_side_chat_stays_apart_until_brought_back_into_the_next_run() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, options(&dir, true), "codex").await;
    seed(&dir);
    run(&service, &thread, "the main work").await;
    // Seed an old side chat through a normal fork, then restore its legacy relation.
    let side = service.family_fork(&thread, false).await;
    run(&service, &side, "a quiet aside").await;
    service.mark_legacy_side(&side);
    let (code, reply) = service
        .send(
            &format!("/api/threads/{side}/fork"),
            json!({ "side": true }),
        )
        .await;
    assert_eq!(code, 400, "{reply}");
    for (path, body) in [
        ("runs", json!({"prompt":"direct"})),
        ("queue", json!({"prompt":"queued"})),
        ("steer", json!({"prompt":"steer"})),
    ] {
        let (status, reply) = service
            .send(&format!("/api/threads/{side}/{path}"), body)
            .await;
        assert_eq!(status, 400, "{reply}");
        assert!(reply.to_string().contains("Chief of Staff"), "{reply}");
    }
    run(&service, &thread, "before the bring back").await;
    let (code, body) = service
        .send(&format!("/api/threads/{side}/bring-back"), json!({}))
        .await;
    assert_eq!(code, 204, "{body}");
    run(&service, &thread, "after the bring back").await;
    run(&service, &thread, "and after that").await;
    let log = std::fs::read_to_string(dir.path().join("launches")).unwrap();
    let lines = |mode: &str| -> Vec<&str> {
        log.lines()
            .filter(|l| l.contains(&format!(r#""mode":"{mode}""#)))
            .collect()
    };
    let (turns, threads) = (lines("codex-turn"), lines("codex-thread"));
    let turn = |prompt: &str| {
        let run = turns.iter().position(|turn| turn.contains(prompt)).unwrap();
        threads[run]
    };
    assert!(!turn("before the bring back").contains("From a side chat"));
    assert!(turn("after the bring back").contains("From a side chat"));
    assert!(turn("after the bring back").contains("a quiet aside"));
    assert!(
        !turn("after the bring back").contains("the main work\\n"),
        "only the aside travels"
    );
    assert!(!turn("and after that").contains("From a side chat"));
}

#[tokio::test]
async fn a_side_chat_can_answer_while_the_parent_keeps_running() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, options(&dir, true), "codex").await;
    seed(&dir);
    let hanging = service.admit(&thread, "[hang]").await;
    super::wait_running(&service, &thread).await;
    let path = format!("/api/threads/{thread}/fork");
    assert_eq!(service.send(&path, json!({})).await.0, 409);
    let (status, side) = service.send(&path, json!({"side": true})).await;
    assert_eq!(status, 201, "{side}");
    assert_eq!(side["lifecycle"]["parent_thread_id"], thread);
    assert_eq!(side["lifecycle"]["relation"], "side_chat");
    assert_eq!(side["lifecycle"]["permission_mode"], "supervised");
    let id = side["id"].as_str().unwrap();
    let own = service.json(&format!("/api/threads/{id}/messages")).await;
    assert!(own.as_array().unwrap().is_empty());
    let (status, reply) = service
        .send(&format!("/api/threads/{id}/fork"), json!({"side": true}))
        .await;
    assert_eq!(status, 400, "{reply}");
    run(&service, id, "private aside").await;
    let parent = service.json(&format!("/api/threads/{thread}")).await;
    assert_eq!(parent["active_run"]["id"], hanging);
    assert!(
        !service
            .json(&format!("/api/threads/{thread}/messages"))
            .await
            .to_string()
            .contains("private aside")
    );
    let (status, reply) = service
        .send(&format!("/api/threads/{id}/bring-back"), json!({}))
        .await;
    assert_eq!(status, 400, "{reply}");
    service
        .send(&format!("/api/runs/{hanging}/cancel"), json!({}))
        .await;
    service.finished(&thread).await;
}

#[tokio::test]
async fn a_side_chat_keeps_its_bounded_snapshot_when_choosing_another_engine() {
    check_side_snapshot(false).await;
}

#[tokio::test]
async fn a_side_chat_keeps_its_snapshot_when_switching_after_a_cancelled_first_turn() {
    check_side_snapshot(true).await;
}

async fn check_side_snapshot(cancel_first_turn: bool) {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, options(&dir, true), "codex").await;
    seed(&dir);
    run(
        &service,
        &thread,
        &format!("oldest marker {}", "x".repeat(40_000)),
    )
    .await;
    run(&service, &thread, "snapshot marker").await;
    let (status, side) = service
        .send(
            &format!("/api/threads/{thread}/fork"),
            json!({"side": true}),
        )
        .await;
    assert_eq!(status, 201, "{side}");
    let id = side["id"].as_str().unwrap();
    run(&service, &thread, "later parent message").await;
    if cancel_first_turn {
        let hanging = service.admit(id, "[hang]").await;
        super::wait_running(&service, id).await;
        service
            .send(&format!("/api/runs/{hanging}/cancel"), json!({}))
            .await;
        assert_eq!(service.finished(id).await, "cancelled");
    }
    let (code, switched) = service
        .send(
            &format!("/api/threads/{id}/switch-engine"),
            json!({"engine":"claude","model":null}),
        )
        .await;
    assert_eq!(code, 200, "{switched}");
    run(&service, id, "independent question").await;
    // Claude receives the handoff as system context, separate from the user's message.
    let launches = service.launches();
    let last_input = |mode: &str| {
        launches
            .iter()
            .rfind(|entry| entry["mode"] == mode)
            .and_then(|entry| entry["args"][0].as_str())
            .expect("Claude launch input")
    };
    assert_eq!(last_input("claude-prompt"), "independent question");
    let context = last_input("claude-context");
    assert!(context.contains("snapshot marker"));
    assert!(!context.contains("oldest marker"));
    assert!(!context.contains("later parent message"));
    assert_eq!(
        service.json(&format!("/api/threads/{thread}")).await["engine"],
        "codex"
    );
    assert!(
        !service
            .json(&format!("/api/threads/{id}/messages"))
            .await
            .to_string()
            .contains("snapshot marker")
    );
}
