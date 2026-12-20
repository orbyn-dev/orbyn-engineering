use super::*;

const ORIGINAL_SHA256: &str = "0682c5f2076f099c34cfdd15a9e063849ed437a49677e6fcc5b4198c76575be5";
const EDITED_SHA256: &str = "1fb9f4097256db2d7b1e13aff79cee44339891a31c556b9cf6093885773b3618";

#[tokio::test]
async fn queued_edit_and_remove_enforce_expected_prompt_cas() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[hang]").await;
    until_running(&service, &thread).await;

    // Bodyless DELETE without query parameter remains backwards-compatible.
    let plain = enqueue(&service, &thread, "drop me").await;
    let plain_id = plain["id"].as_str().unwrap();
    let plain_delete = service
        .client
        .delete(format!("{}/api/queue/{plain_id}", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(plain_delete.status(), 204);

    let item = enqueue(&service, &thread, "original").await;
    let id = item["id"].as_str().unwrap();

    // Matching expected_prompt succeeds.
    let ok_edit = service
        .client
        .patch(format!("{}/api/queue/{id}", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "prompt": "edited", "expected_prompt": "original" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_edit.status(), 200);

    // Stale PATCH returns 409 stale and does not overwrite the newer prompt.
    let stale_edit = service
        .client
        .patch(format!("{}/api/queue/{id}", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "prompt": "clobber", "expected_prompt": "original" }))
        .send()
        .await
        .unwrap();
    assert_eq!(stale_edit.status(), 409);
    let stale_edit_body: Value = stale_edit.json().await.unwrap();
    assert_eq!(stale_edit_body["code"], "stale");
    assert_eq!(queue(&service, &thread).await[0]["prompt"], "edited");

    // Stale DELETE with expected_prompt_sha256 returns 409 stale and preserves the edited row.
    let stale_delete = service
        .client
        .delete(format!(
            "{}/api/queue/{id}?expected_prompt_sha256={ORIGINAL_SHA256}",
            service.url
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(stale_delete.status(), 409);
    let stale_delete_body: Value = stale_delete.json().await.unwrap();
    assert_eq!(stale_delete_body["code"], "stale");
    assert_eq!(queue(&service, &thread).await[0]["prompt"], "edited");

    // Matching DELETE with expected_prompt_sha256 succeeds.
    let ok_delete = service
        .client
        .delete(format!(
            "{}/api/queue/{id}?expected_prompt_sha256={EDITED_SHA256}",
            service.url
        ))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(ok_delete.status(), 204);
    assert!(queue(&service, &thread).await.is_empty());
}
