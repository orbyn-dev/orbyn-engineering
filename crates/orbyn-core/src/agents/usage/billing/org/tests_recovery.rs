use std::sync::{Arc, Mutex};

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

struct ConfigurableFailureBackend {
    inner: MemoryBackend,
    delete_failure: Mutex<Option<Failure>>,
    get_failure: Mutex<Option<Failure>>,
}

impl ConfigurableFailureBackend {
    fn new() -> Self {
        Self {
            inner: MemoryBackend::default(),
            delete_failure: Mutex::new(None),
            get_failure: Mutex::new(None),
        }
    }

    fn set_delete_failure(&self, failure: Option<Failure>) {
        *self.delete_failure.lock().unwrap() = failure;
    }

    fn set_get_failure(&self, failure: Option<Failure>) {
        *self.get_failure.lock().unwrap() = failure;
    }
}

impl SecretBackend for ConfigurableFailureBackend {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        if let Some(failure) = *self.get_failure.lock().unwrap() {
            return Err(failure);
        }
        self.inner.get(service, account)
    }

    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.inner.set(service, account, bytes)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        if let Some(failure) = *self.delete_failure.lock().unwrap() {
            return Err(failure);
        }
        self.inner.delete(service, account)
    }
}

#[test]
fn failed_old_key_delete_on_reconnect_is_tracked_and_drained_on_disconnect() {
    let (_dir, store) = test_store("pending-delete");
    let raw_backend = Arc::new(ConfigurableFailureBackend::new());
    let backend: Arc<dyn SecretBackend> = raw_backend.clone();
    let service = ORG_BILLING_DEV_SERVICE;

    // 1. Connect key A.
    connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: Some("org-a".to_owned()),
            label: Some("key A".to_owned()),
            base_url: None,
        },
    )
    .expect("connect key A");
    let meta_a = read_meta(&store, "openai").unwrap().expect("meta A");
    let account_a = keychain_account("openai", &meta_a.connection_id);
    assert!(backend.get(service, &account_a).unwrap().is_some());

    // 2. Block keychain deletes, then connect key B.
    raw_backend.set_delete_failure(Some(Failure::Blocked));
    connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_KEY_B.to_owned(),
            org_id: Some("org-b".to_owned()),
            label: Some("key B".to_owned()),
            base_url: None,
        },
    )
    .expect("connect key B");
    let meta_b = read_meta(&store, "openai").unwrap().expect("meta B");
    let account_b = keychain_account("openai", &meta_b.connection_id);
    assert_ne!(meta_a.connection_id, meta_b.connection_id);
    assert_eq!(meta_b.pending_delete, vec![meta_a.connection_id.clone()]);
    assert!(backend.get(service, &account_a).unwrap().is_some());
    assert!(backend.get(service, &account_b).unwrap().is_some());

    // 3. Disconnect while blocked must fail and preserve metadata + pending_delete.
    let err = disconnect(&backend, service, &store, "openai").expect_err("blocked disconnect");
    assert!(matches!(err, OrgBillingError::KeychainBlocked));
    let preserved = read_meta(&store, "openai").unwrap().expect("meta kept");
    assert_eq!(preserved.pending_delete, vec![meta_a.connection_id.clone()]);

    // 4. Unblock deletes and disconnect -> BOTH key A and key B must be deleted.
    raw_backend.set_delete_failure(None);
    let disc = disconnect(&backend, service, &store, "openai").expect("disconnect succeeds");
    assert!(disc.disconnected);
    assert!(read_meta(&store, "openai").unwrap().is_none());
    assert!(backend.get(service, &account_a).unwrap().is_none());
    assert!(backend.get(service, &account_b).unwrap().is_none());
}

#[test]
fn corrupt_metadata_does_not_break_overview_and_recovers_on_connect_or_disconnect() {
    let (_dir, store) = test_store("corrupt-meta");
    let backend = mem_backend();
    let service = ORG_BILLING_DEV_SERVICE;

    // Connect Anthropic cleanly.
    connect(
        &backend,
        service,
        &store,
        "anthropic",
        &OrgBillingConnectRequest {
            admin_api_key: "sk-ant-admin-SECRET-111111".to_owned(),
            org_id: None,
            label: Some("Anthropic Org".to_owned()),
            base_url: None,
        },
    )
    .expect("connect anthropic");

    // Inject corrupt JSON for OpenAI.
    store
        .set_setting(&setting_key("openai"), "{not valid json")
        .expect("write corrupt json");

    // Overview must succeed: OpenAI reports corrupt_metadata with a clear message,
    // while Anthropic remains connected.
    let overview = list_overview(&backend, service, &store).expect("overview must not fail");
    let openai = overview
        .connections
        .iter()
        .find(|c| c.provider == "openai")
        .expect("openai entry");
    assert_eq!(openai.status, "corrupt_metadata");
    assert!(
        openai.message.as_deref().is_some_and(|m| !m.is_empty()),
        "corrupt_metadata should include a clear recovery message"
    );
    let anthropic = overview
        .connections
        .iter()
        .find(|c| c.provider == "anthropic")
        .expect("anthropic entry");
    assert_eq!(anthropic.status, "connected");

    // Reconnecting OpenAI replaces the corrupt record cleanly.
    let reconnected = connect(
        &backend,
        service,
        &store,
        "openai",
        &OrgBillingConnectRequest {
            admin_api_key: OPENAI_ADMIN_KEY.to_owned(),
            org_id: Some("org-recovered".to_owned()),
            label: None,
            base_url: None,
        },
    )
    .expect("connect replaces corrupt metadata");
    assert_eq!(reconnected.status, "connected");
    let after_connect = list_overview(&backend, service, &store).expect("overview after recovery");
    assert_eq!(after_connect.connections[0].status, "connected");

    // Corrupt again and verify disconnect() also clears the corrupt record.
    store
        .set_setting(&setting_key("openai"), "<<<corrupt>>>")
        .expect("write corrupt json again");
    let disc = disconnect(&backend, service, &store, "openai").expect("disconnect clears corrupt");
    assert!(disc.disconnected);
    let after_disc = list_overview(&backend, service, &store).expect("overview after disconnect");
    assert_eq!(after_disc.connections[0].status, "disconnected");
}

#[test]
fn keychain_other_failure_maps_to_keychain_failed_in_overview() {
    let (_dir, store) = test_store("other-failure");
    let raw_backend = Arc::new(ConfigurableFailureBackend::new());
    let backend: Arc<dyn SecretBackend> = raw_backend.clone();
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

    raw_backend.set_get_failure(Some(Failure::Other));
    let overview = list_overview(&backend, service, &store).expect("overview");
    assert_eq!(overview.connections[0].status, "keychain_failed");
}
