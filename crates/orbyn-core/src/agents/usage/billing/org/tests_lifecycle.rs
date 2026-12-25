use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_contracts::OrgBillingConnectRequest;
use zeroize::Zeroizing;

use super::*;
use crate::credentials::{Failure, MemoryBackend, SecretBackend};
use crate::store::Store;
use crate::testing::TempDir;

const OPENAI_ADMIN_KEY: &str = "sk-admin-openai-SECRET-998877";
const OPENAI_KEY_B: &str = "sk-admin-openai-SECRET-222222";

fn test_store(epoch: &str) -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("store.sqlite"), epoch).expect("open test store");
    (dir, store)
}

fn mem_backend() -> Arc<dyn SecretBackend> {
    Arc::new(MemoryBackend::default())
}

struct FailDeleteBackend {
    inner: MemoryBackend,
    fail_delete: AtomicBool,
}

impl SecretBackend for FailDeleteBackend {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        self.inner.get(service, account)
    }

    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.inner.set(service, account, bytes)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        if self.fail_delete.load(Ordering::SeqCst) {
            return Err(Failure::Unusable);
        }
        self.inner.delete(service, account)
    }
}

#[test]
fn connect_request_debug_redacts_admin_api_key() {
    let req = OrgBillingConnectRequest {
        admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
        org_id: Some("org-acme-123".to_owned()),
        label: Some("Acme Org".to_owned()),
        base_url: None,
    };
    let debug = format!("{req:?}");
    assert!(!debug.contains(OPENAI_ADMIN_KEY));
    assert!(debug.contains("[REDACTED]"));
    assert!(debug.contains("org-acme-123"));
}

#[test]
fn connect_list_and_disconnect_lifecycle_never_leaks_secret() {
    let (_dir, store) = test_store("lifecycle");
    let backend = mem_backend();
    let service = ORG_BILLING_DEV_SERVICE;

    let initial = list_overview(&backend, service, &store).expect("initial overview");
    assert_eq!(initial.connections.len(), 2);
    assert!(
        initial
            .connections
            .iter()
            .all(|c| c.status == "disconnected")
    );
    for unsupported in ["deepseek", "opencode", "antigravity", "pi", "personal"] {
        let cap = initial
            .providers
            .iter()
            .find(|p| p.provider == unsupported)
            .unwrap_or_else(|| panic!("missing support declaration for {unsupported}"));
        assert!(!cap.supported);
        assert_eq!(cap.status, "unsupported");
    }

    let conn = connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: Some("org-acme-123".to_owned()),
            label: Some("Acme Org".to_owned()),
            base_url: Some("https://billing-proxy.example.com/".to_owned()),
        },
    )
    .expect("connect openai");
    assert_eq!(conn.provider, "openai");
    assert_eq!(conn.status, "connected");
    assert_eq!(conn.org_id.as_deref(), Some("org-acme-123"));
    assert_eq!(
        conn.base_url.as_deref(),
        Some("https://billing-proxy.example.com")
    );

    // Keychain entry is scoped per connection_id and bound to base_url.
    let meta = read_meta(&store, "openai").unwrap().expect("meta");
    let account = keychain_account("openai", &meta.connection_id);
    let saved = backend
        .get(service, &account)
        .expect("read keychain")
        .expect("secret present");
    let parsed = parse_bound_key(&saved, &meta).expect("valid bound key");
    assert_eq!(parsed.expose(), OPENAI_ADMIN_KEY);

    // Overview JSON and stored metadata must never contain the secret.
    let overview = list_overview(&backend, service, &store).expect("overview after connect");
    assert!(
        !serde_json::to_string(&overview)
            .unwrap()
            .contains(OPENAI_ADMIN_KEY)
    );
    let meta_raw = store
        .setting("org_billing.connection.openai")
        .unwrap()
        .unwrap();
    assert!(!meta_raw.contains(OPENAI_ADMIN_KEY));

    // Disconnect removes secret and resets status to disconnected.
    let disc = disconnect(&backend, service, &store, "openai").expect("disconnect openai");
    assert!(disc.disconnected);
    assert!(backend.get(service, &account).unwrap().is_none());
    let after = list_overview(&backend, service, &store).expect("overview after disconnect");
    assert_eq!(after.connections[0].status, "disconnected");
}

#[test]
fn separate_data_dirs_do_not_collide_and_tampered_base_url_is_refused() {
    let (_d1, store1) = test_store("data-dir-1");
    let (_d2, store2) = test_store("data-dir-2");
    let shared_backend = mem_backend();
    let service = ORG_BILLING_DEV_SERVICE;

    connect(
        &shared_backend,
        service,
        &store1,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: None,
            label: Some("dir1".to_owned()),
            base_url: Some("https://dir1.example.com".to_owned()),
        },
    )
    .expect("connect dir1");
    connect(
        &shared_backend,
        service,
        &store2,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_KEY_B.to_owned(),
            org_id: None,
            label: Some("dir2".to_owned()),
            base_url: Some("https://dir2.example.com".to_owned()),
        },
    )
    .expect("connect dir2");

    // Disconnecting dir2 must NOT delete dir1's keychain entry.
    disconnect(&shared_backend, service, &store2, "openai").expect("disconnect dir2");
    let ov1 = list_overview(&shared_backend, service, &store1).unwrap();
    assert_eq!(ov1.connections[0].status, "connected");

    // Tampering with stored base_url in SQLite causes binding mismatch refusal.
    let mut tampered = read_meta(&store1, "openai").unwrap().unwrap();
    tampered.base_url = Some("https://attacker.example.com".to_owned());
    write_meta(&store1, &tampered).unwrap();
    let account = keychain_account("openai", &tampered.connection_id);
    let raw = shared_backend.get(service, &account).unwrap().unwrap();
    assert!(matches!(
        parse_bound_key(&raw, &tampered),
        Err(OrgBillingError::KeyBindingMismatch(_))
    ));
    let ov_tampered = list_overview(&shared_backend, service, &store1).unwrap();
    assert_eq!(ov_tampered.connections[0].status, "binding_mismatch");
}

#[test]
fn metadata_write_failure_rolls_back_first_connect_and_replacement() {
    let (_dir, store) = test_store("rollback");
    let backend = mem_backend();
    let service = ORG_BILLING_DEV_SERVICE;

    // 1. First connect failure deletes newly written keychain entry.
    let err = connect_with_writer(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: None,
            label: None,
            base_url: Some("https://first.example.com".to_owned()),
        },
        |_, _| Err(OrgBillingError::Store("injected disk full".to_owned())),
    )
    .expect_err("first connect must fail");
    assert!(matches!(err, OrgBillingError::Store(_)));
    assert!(read_meta(&store, "openai").unwrap().is_none());

    // 2. Establish valid connection A, then inject failure on replacement B.
    connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: Some("org-a".to_owned()),
            label: None,
            base_url: Some("https://a.example.com".to_owned()),
        },
    )
    .expect("connect A");
    let meta_a = read_meta(&store, "openai").unwrap().unwrap();

    let err_b = connect_with_writer(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_KEY_B.to_owned(),
            org_id: Some("org-b".to_owned()),
            label: None,
            base_url: Some("https://b.example.com".to_owned()),
        },
        |_, _| Err(OrgBillingError::Store("injected write fail".to_owned())),
    )
    .expect_err("replacement must fail");
    assert!(matches!(err_b, OrgBillingError::Store(_)));

    // Prior connection A (key A + endpoint A) remains completely intact.
    let after = read_meta(&store, "openai").unwrap().unwrap();
    assert_eq!(after.connection_id, meta_a.connection_id);
    assert_eq!(after.base_url.as_deref(), Some("https://a.example.com"));
    let account_a = keychain_account("openai", &after.connection_id);
    let raw_a = backend
        .get(service, &account_a)
        .unwrap()
        .expect("key A still intact");
    assert_eq!(
        parse_bound_key(&raw_a, &after).unwrap().expose(),
        OPENAI_ADMIN_KEY
    );
}

#[test]
fn disconnect_fails_honestly_when_keychain_delete_fails_and_preserves_meta() {
    let (_dir, store) = test_store("disc-fail");
    let backend: Arc<dyn SecretBackend> = Arc::new(FailDeleteBackend {
        inner: MemoryBackend::default(),
        fail_delete: AtomicBool::new(true),
    });
    let service = ORG_BILLING_DEV_SERVICE;

    connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: None,
            label: None,
            base_url: None,
        },
    )
    .expect("connect");

    let err = disconnect(&backend, service, &store, "openai").expect_err("delete must fail");
    assert!(matches!(err, OrgBillingError::KeychainUnavailable));
    // Metadata stays present so the user can retry disconnect.
    assert!(read_meta(&store, "openai").unwrap().is_some());
}

#[test]
fn concurrent_connect_and_disconnect_never_leave_torn_binding() {
    let (_dir, store) = test_store("concurrent");
    let store = Arc::new(store);
    let backend = mem_backend();
    let service = ORG_BILLING_DEV_SERVICE;

    let mut handles = Vec::new();
    for i in 0..8 {
        let store = Arc::clone(&store);
        let backend = Arc::clone(&backend);
        handles.push(std::thread::spawn(move || {
            for round in 0..6 {
                if (i + round) % 3 == 0 {
                    let _ = disconnect(&backend, service, &store, "openai");
                } else {
                    let url = format!("https://worker-{i}-{round}.example.com");
                    let key = format!("sk-admin-worker-{i}-{round}-SECRET");
                    let _ = connect(
                        &backend,
                        service,
                        &store,
                        "openai",
                        &OrgBillingConnectRequest {
                            admin_api_key: key,
                            org_id: None,
                            label: None,
                            base_url: Some(url),
                        },
                    );
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("thread join");
    }

    // Final state must be either cleanly disconnected or cleanly bound (never binding_mismatch).
    let ov = list_overview(&backend, service, &store).expect("overview");
    assert!(
        matches!(
            ov.connections[0].status.as_str(),
            "connected" | "disconnected"
        ),
        "unexpected torn state: {:?}",
        ov.connections[0]
    );
}

#[test]
fn reconnect_changing_endpoint_clears_last_synced_at() {
    let (_dir, store) = test_store("rebind-reset");
    let backend = mem_backend();
    let service = ORG_BILLING_DEV_SERVICE;

    connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: Some("org-1".to_owned()),
            label: None,
            base_url: Some("https://one.example.com".to_owned()),
        },
    )
    .expect("connect");
    let mut m = read_meta(&store, "openai").unwrap().unwrap();
    m.last_synced_at = Some("2026-10-10T00:00:00Z".to_owned());
    write_meta(&store, &m).unwrap();

    // Changing base_url clears last_synced_at.
    let updated = connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_KEY_B.to_owned(),
            org_id: Some("org-1".to_owned()),
            label: None,
            base_url: Some("https://two.example.com".to_owned()),
        },
    )
    .expect("reconnect");
    assert_eq!(updated.last_synced_at, None);
}

#[test]
fn unsupported_providers_and_invalid_urls_are_rejected_honestly() {
    let (_dir, store) = test_store("unsupported");
    let backend = mem_backend();
    let service = ORG_BILLING_DEV_SERVICE;

    for provider in [
        "deepseek",
        "opencode",
        "antigravity",
        "pi",
        "unknown-vendor",
    ] {
        let err = connect(
            &backend,
            service,
            &store,
            provider,
            &OrgBillingConnectRequest {
                admin_api_key: "sk-some-key".to_owned(),
                org_id: None,
                label: None,
                base_url: None,
            },
        )
        .expect_err("unsupported provider must fail");
        assert!(matches!(err, OrgBillingError::UnsupportedProvider(_)));
    }

    for bad_url in [
        "ftp://example.com",
        "http://billing.example.com",
        "https://user:pass@example.com",
        "https://example.com?token=1",
        "not-a-url",
    ] {
        let err = connect(
            &backend,
            service,
            &store,
            "openai",
            &OrgBillingConnectRequest {
                admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
                org_id: None,
                label: None,
                base_url: Some(bad_url.to_owned()),
            },
        )
        .expect_err("invalid base_url must fail");
        assert!(
            matches!(err, OrgBillingError::InvalidBaseUrl(_)),
            "expected InvalidBaseUrl for {bad_url}, got {err:?}"
        );
    }

    for ok_loopback in [
        "http://127.0.0.1:8080",
        "http://localhost:8080",
        "http://[::1]:8080",
    ] {
        assert!(
            validate_base_url(ok_loopback).is_ok(),
            "expected loopback URL {ok_loopback} to be accepted"
        );
    }

    for bad_org in ["org-123\r\nX-Injected: 1", "org-\x00bad"] {
        let err = connect(
            &backend,
            service,
            &store,
            "openai",
            &OrgBillingConnectRequest {
                admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
                org_id: Some(bad_org.to_owned()),
                label: None,
                base_url: None,
            },
        )
        .expect_err("invalid org_id must fail");
        assert!(
            matches!(err, OrgBillingError::InvalidInput(_)),
            "expected InvalidInput for {bad_org:?}, got {err:?}"
        );
    }
}
