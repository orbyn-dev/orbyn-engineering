use super::*;

#[tokio::test]
async fn local_secret_actions_require_person_and_exact_revision_without_echoing_keys() {
    const SENTINEL: &str = "test-only-harness-marker";
    const PATH: &str = "/api/harness/profiles/isolated/secret";
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let svc = Service::start(
        &data,
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![
                ("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()),
                ("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into()),
                ("ORBYN_E2E_KEYCHAIN_UNAVAILABLE".into(), "1".into()),
            ],
        },
    );
    let key = svc.person_key.as_deref().unwrap();
    let mut spec = local_payload("isolated", "Isolated", "http://127.0.0.1:11434");
    spec["auth_mode"] = json!("bearer_key");
    spec["api_key"] = json!(SENTINEL);
    let (status, created) = post_profile(&svc, spec.clone(), Some(key)).await;
    assert_eq!(status, 200);
    assert!(!created.to_string().contains(SENTINEL));
    let revision = created["revision"].as_u64().unwrap();
    let file = data.join("harness/auth.json");
    let original = std::fs::read(&file).unwrap();
    spec["expected_revision"] = json!(revision + 1);
    spec["endpoint_url"] = json!("http://127.0.0.1:11435");
    let stale = json!({"api_key": SENTINEL, "expected_revision": revision + 1});
    for (status, err) in [
        post_profile(&svc, spec, Some(key)).await,
        call(&svc, Method::PUT, PATH, Some(stale), Some(key)).await,
    ] {
        assert_eq!(
            (status, err["code"].as_str()),
            (409, Some("rebind_required"))
        );
        assert!(!err.to_string().contains(SENTINEL));
    }
    for action in ["import_legacy", "remove_legacy"] {
        let request = json!({"action": action, "expected_revision": revision});
        let (status, err) = call(&svc, Method::PUT, PATH, Some(request), None).await;
        assert_eq!(
            (status, err["code"].as_str()),
            (403, Some("person_required"))
        );
        let stale = json!({"action": action, "expected_revision": revision + 1});
        let (status, err) = call(&svc, Method::PUT, PATH, Some(stale), Some(key)).await;
        assert_eq!(
            (status, err["code"].as_str()),
            (409, Some("rebind_required"))
        );
        assert!(!err.to_string().contains(SENTINEL));
    }
    for body in [
        json!({"api_key": SENTINEL, "expected_revision": null}),
        json!({"api_key": SENTINEL, "action": "remove_legacy", "expected_revision": revision}),
        json!({"api_key": SENTINEL, "extra": true}),
        json!({"action": "import_legacy"}),
        json!({"action": "import_legacy", "expected_revision": revision, "extra": SENTINEL}),
        json!({"action": {"remove_legacy": null}, "expected_revision": revision}),
        json!({"action": SENTINEL, "expected_revision": revision}),
    ] {
        let (status, err) = call(&svc, Method::PUT, PATH, Some(body), Some(key)).await;
        assert_eq!((status, err["code"].as_str()), (400, Some("invalid_input")));
        assert!(!err.to_string().contains(SENTINEL));
    }
    assert!(std::fs::read(&file).unwrap() == original);

    // A new process can recover the key even while its keychain is unavailable.
    let svc = svc.restart();
    let profiles = svc.json("/api/harness/profiles").await;
    assert_eq!(profiles["local_credential_store"], true);
    assert_eq!(profiles["profiles"][0]["has_credential"], true);
    assert!(!profiles.to_string().contains(SENTINEL));
    std::fs::write(&file, b"damaged").unwrap();
    let (status, err) = call(
        &svc,
        Method::PUT,
        PATH,
        Some(json!({"api_key": SENTINEL})),
        svc.person_key.as_deref(),
    )
    .await;
    assert_eq!(
        (status, err["code"].as_str()),
        (503, Some("local_credential_store"))
    );
    assert!(!err.to_string().contains(SENTINEL));
    assert!(std::fs::read(&file).unwrap() == b"damaged");
    let (status, err) = call(
        &svc,
        Method::DELETE,
        "/api/harness/profiles/isolated",
        None,
        svc.person_key.as_deref(),
    )
    .await;
    assert_eq!(
        (status, err["code"].as_str()),
        (503, Some("local_credential_cleanup"))
    );
    assert!(!err.to_string().contains(SENTINEL));
    assert_eq!(
        svc.json("/api/harness/profiles").await["profiles"],
        json!([])
    );
    assert!(std::fs::read(&file).unwrap() == b"damaged");
}

#[tokio::test]
async fn destructive_confirmations_and_key_saves_honor_the_displayed_revision() {
    let dir = TempDir::new();
    let svc = Service::start(
        &dir.path().join("data"),
        Options {
            args: Vec::new(),
            env: vec![("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into())],
        },
    );
    let mut spec = local_payload("confirmed", "Confirmed", "http://127.0.0.1:11434");
    spec["auth_mode"] = json!("bearer_key");
    spec["api_key"] = json!("first-synthetic-key");
    let (status, created) = post_profile(&svc, spec, None).await;
    assert_eq!(status, 200);
    let initial = created["revision"].as_u64().unwrap();
    let base = "/api/harness/profiles/confirmed";
    let secret = format!("{base}/secret");
    let update = json!({"api_key": "second-synthetic-key", "expected_revision": initial});
    let (status, rotated) = call(&svc, Method::PUT, &secret, Some(update), None).await;
    assert_eq!(status, 200);
    let current = rotated["revision"].as_u64().unwrap();
    for (method, path) in [
        (
            Method::POST,
            format!("{base}/revoke?expected_revision={initial}"),
        ),
        (
            Method::DELETE,
            format!("{base}?expected_revision={initial}"),
        ),
    ] {
        let (status, err) = call(&svc, method, &path, None, None).await;
        assert_eq!(
            (status, err["code"].as_str()),
            (409, Some("rebind_required"))
        );
    }
    let revoke = format!("{base}/revoke?expected_revision={current}");
    let (status, revoked) = call(&svc, Method::POST, &revoke, None, None).await;
    assert_eq!(status, 200);
    let next = revoked["revision"].as_u64().unwrap();
    assert!(next > current);
    let stale = json!({"api_key": "third-synthetic-key", "expected_revision": current});
    assert_eq!(
        call(&svc, Method::PUT, &secret, Some(stale), None).await.0,
        409
    );
    let delete = format!("{base}?expected_revision={next}");
    assert_eq!(call(&svc, Method::DELETE, &delete, None, None).await.0, 204);
}
