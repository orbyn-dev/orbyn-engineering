use super::*;

#[tokio::test]
async fn reorder_waits_for_the_active_turn_and_rejects_a_stale_view() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;
    let mut rows = Vec::new();
    for n in 1..=8 {
        rows.push(enqueue(&service, &thread, &format!("item {n}")).await);
    }
    let ids: Vec<_> = rows.iter().map(|row| &row["id"]).collect();
    let path = format!("/api/threads/{thread}/queue/reorder");
    let request = json!({"id": ids[7], "before_id": ids[1], "expected_ids": ids});
    let (code, body) = service.send(&path, request.clone()).await;
    assert_eq!(code, 200, "{body}");
    rows[1..].rotate_right(1);
    assert_eq!(body, json!(rows));
    assert_eq!(service.send(&path, request).await.0, 409);
    assert_eq!(queue(&service, &thread).await, rows);
    assert_eq!(service.run_state(&thread).await, "running");

    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/steer"),
            json!({"prompt": "finish"}),
        )
        .await;
    assert_eq!(code, 202);
    // Nine protocol processes can outlast the shared two-prompt timeout on Windows.
    support::poll_until(Duration::from_secs(60), || async {
        if !queue(&service, &thread).await.is_empty() {
            return None;
        }
        let body = service.json(&format!("/api/threads/{thread}")).await;
        (body["active_run"].is_null() && body["last_run_state"] == "completed").then_some(())
    })
    .await
    .expect("the eight waiting prompts did not finish");
    assert!(queue(&service, &thread).await.is_empty());
    assert_eq!(
        service
            .audit(&thread)
            .await
            .iter()
            .filter(|row| row["action"] == "run.admit")
            .count(),
        9
    );
}
