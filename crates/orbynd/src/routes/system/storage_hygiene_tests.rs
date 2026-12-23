//! HTTP tests for `/api/diagnostics/storage-hygiene` and `/api/diagnostics/storage-hygiene/prune`.

use serde_json::json;

use super::fixture;

#[tokio::test]
async fn storage_hygiene_enforces_auth_person_key_local_only_and_validation() {
    let local = fixture::serve_configured(
        "storage-hygiene-local",
        false,
        fixture::person_access("person-key"),
        "token",
        |_, _| {},
    );

    // 1. Unauthenticated requests get 401.
    let (status, _) = local
        .call_as("GET", "/api/diagnostics/storage-hygiene", None, None, None)
        .await;
    assert_eq!(status, 401);
    let (status, _) = local
        .call_as(
            "POST",
            "/api/diagnostics/storage-hygiene/prune",
            Some(json!({ "retention_days": 30 })),
            None,
            None,
        )
        .await;
    assert_eq!(status, 401);

    // 2. GET preview works with bearer token alone (Local read) and defaults to 30 days.
    let (status, body) = local
        .call_as(
            "GET",
            "/api/diagnostics/storage-hygiene",
            None,
            Some("token"),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["retention_days"], 30);
    assert_eq!(body["dry_run"], true);
    assert_eq!(body["deleted_events"], 0);
    assert_eq!(body["deleted_items"], 0);

    // 3. Invalid retention_days == 0 fails closed with 400 on GET and POST.
    let (status, _) = local
        .call_as(
            "GET",
            "/api/diagnostics/storage-hygiene?retention_days=0",
            None,
            Some("token"),
            None,
        )
        .await;
    assert_eq!(status, 400);

    // 4. POST prune without person key is refused with 403 person_required.
    let (status, body) = local
        .call_as(
            "POST",
            "/api/diagnostics/storage-hygiene/prune",
            Some(json!({ "retention_days": 30 })),
            Some("token"),
            None,
        )
        .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("person_required"))
    );

    // 5. POST prune with person key and retention_days == 0 fails closed with 400.
    let (status, _) = local
        .call_as(
            "POST",
            "/api/diagnostics/storage-hygiene/prune",
            Some(json!({ "retention_days": 0 })),
            Some("token"),
            Some("person-key"),
        )
        .await;
    assert_eq!(status, 400);

    // 6. POST prune with dry_run: true returns dry_run: true; dry_run: false runs prune.
    let (status, body) = local
        .call_as(
            "POST",
            "/api/diagnostics/storage-hygiene/prune",
            Some(json!({ "retention_days": 30, "dry_run": true })),
            Some("token"),
            Some("person-key"),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["dry_run"], true);

    let (status, body) = local
        .call_as(
            "POST",
            "/api/diagnostics/storage-hygiene/prune",
            Some(json!({ "retention_days": 30, "dry_run": false })),
            Some("token"),
            Some("person-key"),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["dry_run"], false);

    // 7. Remote viewer can read GET preview, but POST prune is refused with 403 local_only.
    let remote = fixture::serve_configured(
        "storage-hygiene-remote",
        true,
        fixture::person_access("person-key"),
        "token",
        |_, _| {},
    );
    let (status, _) = remote
        .call_as(
            "GET",
            "/api/diagnostics/storage-hygiene?retention_days=7",
            None,
            Some("token"),
            None,
        )
        .await;
    assert_eq!(status, 200);

    let (status, body) = remote
        .call_as(
            "POST",
            "/api/diagnostics/storage-hygiene/prune",
            Some(json!({ "retention_days": 30 })),
            Some("token"),
            Some("person-key"),
        )
        .await;
    assert_eq!((status, body["code"].as_str()), (403, Some("local_only")));
}
