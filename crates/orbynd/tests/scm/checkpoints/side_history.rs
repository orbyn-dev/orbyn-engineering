use super::{TempDir, json, options, run, seed, setup};

#[tokio::test]
async fn a_side_chat_stays_apart_until_brought_back_into_the_next_run() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, options(&dir, true), "codex").await;
    seed(&dir);
    run(&service, &thread, "the main work").await;
    let (code, side) = service
        .send(
            &format!("/api/threads/{thread}/fork"),
            json!({ "side": true }),
        )
        .await;
    assert_eq!(code, 400, "{side}");
    // Seed an old side chat through a normal fork, then restore its legacy relation.
    let side = service.family_fork(&thread, false).await;
    run(&service, &side, "a quiet aside").await;
    service.mark_legacy_side(&side);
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
