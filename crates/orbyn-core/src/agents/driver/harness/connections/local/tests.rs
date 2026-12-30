use std::sync::Arc;

use super::super::STORAGE_KEY;
use super::super::secret_tests::{keyed_spec, plan_for};
use super::*;
use crate::agents::driver::harness::credentials::LocalHarnessCredentialResolver;
use crate::credentials::{Failure, INSTANCE_ENV_DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::store::Store;
use crate::testing::TempDir;

const URL: &str = "https://one.example/v1";
const SLOT: &str = "harness:one/API_KEY";
const FIRST: &str = "synthetic-first-local-value";
const NEXT: &str = "synthetic-second-local-value";

struct Fixture {
    store: Arc<Store>,
    backend: Arc<MemoryBackend>,
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.sqlite3"), "local").unwrap();
        Self {
            dir,
            store: Arc::new(store),
            backend: Arc::default(),
        }
    }

    fn secrets(&self) -> InstanceSecrets {
        InstanceSecrets::new(self.backend.clone(), INSTANCE_ENV_DEV_SERVICE)
    }

    fn open(&self) -> HarnessConnectionsManager {
        let resolver = LocalHarnessCredentialResolver::new(self.dir.path(), self.secrets());
        let mgr = HarnessConnectionsManager::new(self.store.clone(), Arc::new(resolver));
        mgr.hydrate_bound_credentials().unwrap();
        mgr
    }

    fn legacy(&self) -> ManagedProviderProfile {
        let mgr = self.open();
        let p = mgr
            .upsert_profile(keyed_spec("one", "One", URL, None))
            .unwrap();
        assert_eq!(p.credential_status, CredentialStatus::Missing);
        assert!(!p.legacy_key_possible);
        let mut saved: serde_json::Value =
            serde_json::from_str(&self.store.setting(STORAGE_KEY).unwrap().unwrap()).unwrap();
        let record = saved["profiles"]["one"].as_object_mut().unwrap();
        record.remove("credential_status");
        record.remove("legacy_key_possible");
        self.store
            .set_setting(STORAGE_KEY, &saved.to_string())
            .unwrap();
        self.secrets()
            .save("harness:one", "API_KEY", FIRST)
            .unwrap();
        self.secrets()
            .connection_bindings()
            .set(
                "harness:one",
                Some(&p.normalized_route),
                &["API_KEY".into()],
            )
            .unwrap();
        mgr.get_profile("one").unwrap()
    }
}

fn check_key(mgr: &HarnessConnectionsManager, p: &ManagedProviderProfile, expected: &str) {
    let key = mgr.credentials.resolve(&plan_for(p)).unwrap().unwrap();
    assert!(key.expose() == expected);
    assert!(p.has_credential);
    assert_eq!(p.credential_status, CredentialStatus::Available);
    assert!(!serde_json::to_string(p).unwrap().contains(expected));
    assert!(
        !mgr.store
            .setting(STORAGE_KEY)
            .unwrap()
            .unwrap()
            .contains(expected)
    );
}

#[test]
fn a_key_saved_before_activation_remains_explicitly_importable() {
    use crate::agents::driver::harness::credentials::InstanceSecretHarnessResolver;
    let f = Fixture::new();
    let old = HarnessConnectionsManager::new(
        f.store.clone(),
        Arc::new(InstanceSecretHarnessResolver::new(f.secrets())),
    );
    let saved = old
        .upsert_profile(keyed_spec("one", "One", URL, Some(FIRST)))
        .unwrap();
    assert!(saved.has_credential);
    drop(old);
    let before = f.backend.get_calls();
    let mgr = f.open();
    let p = mgr.get_profile("one").unwrap();
    assert!(p.legacy_key_possible && !p.has_credential);
    assert_eq!(p.credential_status, CredentialStatus::Legacy);
    assert_eq!(f.backend.get_calls(), before);
    let imported = mgr.import_legacy_secret("one", p.revision).unwrap();
    check_key(&f.open(), &imported, FIRST);
}

#[test]
fn restart_rotation_destination_change_and_recreation_never_touch_keychain() {
    let f = Fixture::new();
    f.backend.fail_with(Some(Failure::Blocked));
    let p = f
        .open()
        .upsert_profile(keyed_spec("one", "One", URL, Some(FIRST)))
        .unwrap();
    let mgr = f.open();
    check_key(&mgr, &mgr.get_profile("one").unwrap(), FIRST);
    let mut forged = plan_for(&p);
    forged.profile_id = "two".into();
    assert!(mgr.credentials.resolve(&forged).is_err());
    forged = plan_for(&p);
    forged.auth_mode = AuthMode::AnthropicApiKey;
    assert!(mgr.credentials.resolve(&forged).is_err());
    let next = mgr
        .save_profile_secret("one", RedactedSecret::new(NEXT))
        .unwrap();
    assert!(next.revision > p.revision);
    assert!(mgr.credentials.resolve(&plan_for(&p)).is_err());
    check_key(&mgr, &next, NEXT);
    for route in ["https://other.example/v1", URL] {
        let changed = mgr
            .upsert_profile(keyed_spec("one", "One", route, None))
            .unwrap();
        assert_eq!(changed.credential_status, CredentialStatus::BindingMismatch);
        assert!(!f.open().get_profile("one").unwrap().has_credential);
    }
    mgr.save_profile_secret("one", RedactedSecret::new(NEXT))
        .unwrap();
    mgr.revoke_profile_credential("one").unwrap();
    assert_eq!(
        f.open().get_profile("one").unwrap().credential_status,
        CredentialStatus::Revoked
    );
    mgr.delete_profile("one").unwrap();
    let fresh = f
        .open()
        .upsert_profile(keyed_spec("one", "One", URL, None))
        .unwrap();
    assert!(!fresh.has_credential && !fresh.legacy_key_possible);
    assert_eq!(f.backend.get_calls(), 0);
    assert!(f.backend.accounts().is_empty());
}

#[test]
fn failed_profile_commit_and_abandoned_stage_preserve_old_key() {
    let f = Fixture::new();
    let mgr = f.open();
    let p = mgr
        .upsert_profile(keyed_spec("one", "One", URL, Some(FIRST)))
        .unwrap();
    let conn = rusqlite::Connection::open(f.dir.path().join("orbyn.sqlite3")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER refuse_profile BEFORE INSERT ON settings
        WHEN NEW.key='harness_connections:state' BEGIN SELECT RAISE(ABORT,'fixture'); END;",
    )
    .unwrap();
    assert!(matches!(
        mgr.save_profile_secret("one", RedactedSecret::new(NEXT)),
        Err(HarnessConnectionError::Storage(_))
    ));
    conn.execute_batch("DROP TRIGGER refuse_profile").unwrap();
    check_key(&mgr, &p, FIRST);
    let staged = mgr.retired_revision().unwrap() + 1;
    mgr.retire_revision(staged).unwrap();
    mgr.credentials
        .stage_secret(
            SLOT,
            &p.normalized_route,
            staged,
            p.auth_mode,
            &RedactedSecret::new(NEXT),
        )
        .unwrap();
    let restarted = f.open();
    check_key(&restarted, &p, FIRST);
    let mut stale = plan_for(&p);
    stale.revision = staged;
    assert!(restarted.credentials.resolve(&stale).is_err());
    let rotated = restarted
        .save_profile_secret("one", RedactedSecret::new(NEXT))
        .unwrap();
    assert!(rotated.revision > staged);
    check_key(&f.open(), &rotated, NEXT);
}

#[test]
fn explicit_import_and_removal_are_separate_and_revision_checked() {
    let f = Fixture::new();
    let legacy = f.legacy();
    assert_eq!(legacy.credential_status, CredentialStatus::Legacy);
    let reads = f.backend.get_calls();
    let mgr = f.open();
    assert!(
        mgr.import_legacy_secret("one", legacy.revision + 1)
            .is_err()
    );
    assert_eq!(reads, f.backend.get_calls());
    assert!(mgr.remove_legacy_secret("one", legacy.revision).is_err());
    assert!(f.backend.bytes(INSTANCE_ENV_DEV_SERVICE, SLOT).is_some());
    let imported = mgr.import_legacy_secret("one", legacy.revision).unwrap();
    assert!(imported.legacy_key_possible);
    check_key(&mgr, &imported, FIRST);
    assert!(mgr.import_legacy_secret("one", imported.revision).is_err());
    assert!(mgr.remove_legacy_secret("one", legacy.revision).is_err());
    assert!(f.backend.bytes(INSTANCE_ENV_DEV_SERVICE, SLOT).is_some());
    let path = f.dir.path().join("harness/auth.json");
    let valid = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"{broken").unwrap();
    assert!(mgr.remove_legacy_secret("one", imported.revision).is_err());
    assert!(f.backend.bytes(INSTANCE_ENV_DEV_SERVICE, SLOT).is_some());
    std::fs::write(path, valid).unwrap();
    let clean = mgr.remove_legacy_secret("one", imported.revision).unwrap();
    assert!(!clean.legacy_key_possible);
    assert!(f.backend.bytes(INSTANCE_ENV_DEV_SERVICE, SLOT).is_none());
    check_key(&f.open(), &clean, FIRST);
}

#[test]
fn denied_import_allows_reentry_without_keychain_and_never_revives_after_revoke() {
    let f = Fixture::new();
    let legacy = f.legacy();
    f.backend.fail_with(Some(Failure::AccessDenied));
    let mgr = f.open();
    assert!(matches!(
        mgr.import_legacy_secret("one", legacy.revision),
        Err(HarnessConnectionError::KeychainAccessDenied)
    ));
    let reads = f.backend.get_calls();
    let saved = mgr
        .save_profile_secret("one", RedactedSecret::new(NEXT))
        .unwrap();
    check_key(&f.open(), &saved, NEXT);
    let revoked = mgr.revoke_profile_credential("one").unwrap();
    assert!(mgr.import_legacy_secret("one", revoked.revision).is_err());
    assert_eq!(reads, f.backend.get_calls());
    assert!(f.backend.bytes(INSTANCE_ENV_DEV_SERVICE, SLOT).is_some());
}

#[test]
fn unreadable_store_is_never_overwritten_by_rotation() {
    let f = Fixture::new();
    let mgr = f.open();
    mgr.upsert_profile(keyed_spec("one", "One", URL, Some(FIRST)))
        .unwrap();
    let path = f.dir.path().join("harness/auth.json");
    let valid = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"{broken").unwrap();
    let mgr = f.open();
    assert_eq!(
        mgr.get_profile("one").unwrap().credential_status,
        CredentialStatus::Damaged
    );
    assert!(matches!(
        mgr.save_profile_secret("one", RedactedSecret::new(NEXT)),
        Err(HarnessConnectionError::LocalCredentialStore)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    std::fs::write(path, valid).unwrap();
    check_key(&mgr, &mgr.list_profiles().unwrap()[0], FIRST);
}

#[test]
fn external_slots_keep_their_backend_and_same_model_profiles_are_isolated() {
    let f = Fixture::new();
    let mgr = f.open();
    let a = mgr
        .upsert_profile(keyed_spec("one", "One", URL, Some(FIRST)))
        .unwrap();
    let b = mgr
        .upsert_profile(keyed_spec(
            "two",
            "Two",
            "https://other.example/v1",
            Some(NEXT),
        ))
        .unwrap();
    assert_eq!(a.model_id, b.model_id);
    let restarted = f.open();
    check_key(&restarted, &a, FIRST);
    check_key(&restarted, &b, NEXT);
    let mut crossed = plan_for(&a);
    crossed.normalized_route.clone_from(&b.normalized_route);
    assert!(restarted.credentials.resolve(&crossed).is_err());
    let mut external = keyed_spec("ext", "External", URL, None);
    external.credential_ref = Some("cli-one/OPENAI_API_KEY".into());
    let secrets = f.secrets();
    secrets
        .save("cli-one", "OPENAI_API_KEY", "synthetic-external")
        .unwrap();
    secrets
        .connection_bindings()
        .set(
            "cli-one",
            Some(&a.normalized_route),
            &["OPENAI_API_KEY".into()],
        )
        .unwrap();
    let ext = restarted.upsert_profile(external).unwrap();
    check_key(&restarted, &ext, "synthetic-external");
    let path = f.dir.path().join("harness/auth.json");
    assert!(
        !std::fs::read_to_string(path)
            .unwrap()
            .contains("synthetic-external")
    );
    restarted.delete_profile("ext").unwrap();
    assert!(
        f.backend
            .bytes(INSTANCE_ENV_DEV_SERVICE, "cli-one/OPENAI_API_KEY")
            .is_some()
    );
    check_key(&restarted, &a, FIRST);
    check_key(&restarted, &b, NEXT);
}

#[test]
fn legacy_destination_round_trip_cannot_reauthorize_import() {
    let f = Fixture::new();
    f.legacy();
    let reads = f.backend.get_calls();
    let mgr = f.open();
    for url in ["https://other.example/v1", URL] {
        let p = mgr
            .upsert_profile(keyed_spec("one", "One", url, None))
            .unwrap();
        assert!(p.legacy_key_possible);
        assert_eq!(p.credential_status, CredentialStatus::BindingMismatch);
        assert!(mgr.import_legacy_secret("one", p.revision).is_err());
    }
    assert_eq!(reads, f.backend.get_calls());
    assert!(f.backend.bytes(INSTANCE_ENV_DEV_SERVICE, SLOT).is_some());
}

#[test]
fn explicit_import_preserves_denial_on_index_or_value_after_binding_lookup() {
    for account in ["harness:one/__keys__", SLOT] {
        let f = Fixture::new();
        let legacy = f.legacy();
        f.backend
            .deny_item_access(INSTANCE_ENV_DEV_SERVICE, account);
        let mgr = f.open();
        assert!(matches!(
            mgr.import_legacy_secret("one", legacy.revision),
            Err(HarnessConnectionError::KeychainAccessDenied)
        ));
        assert_eq!(
            mgr.get_profile("one").unwrap().credential_status,
            CredentialStatus::Legacy
        );
        assert!(!f.dir.path().join("harness/auth.json").exists());
        assert!(
            f.backend
                .is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, account)
        );
    }
}

#[test]
fn stale_editor_cannot_replace_a_rotated_key_or_recreate_a_deleted_profile() {
    let f = Fixture::new();
    let mgr = f.open();
    let spec = keyed_spec("one", "One", URL, Some(FIRST));
    let initial = mgr
        .upsert_profile_if_revision(spec.clone(), Some(0))
        .unwrap();
    let newer = mgr
        .upsert_profile_if_revision(
            keyed_spec("one", "One", URL, Some(NEXT)),
            Some(initial.revision),
        )
        .unwrap();
    assert!(matches!(
        mgr.upsert_profile_if_revision(spec.clone(), Some(initial.revision)),
        Err(HarnessConnectionError::EndpointChangedRebindRequired { .. })
    ));
    check_key(&f.open(), &newer, NEXT);
    mgr.delete_profile("one").unwrap();
    assert!(matches!(
        mgr.upsert_profile_if_revision(spec, Some(newer.revision)),
        Err(HarnessConnectionError::EndpointChangedRebindRequired {
            current_revision: 0,
            ..
        })
    ));
    assert!(mgr.list_profiles().unwrap().is_empty());
}

#[test]
fn revoke_retires_open_editors_and_stale_confirmations_cannot_touch_a_recreated_key() {
    let f = Fixture::new();
    let mgr = f.open();
    let initial = mgr
        .upsert_profile(keyed_spec("one", "One", URL, Some(FIRST)))
        .unwrap();
    let stale = Some(initial.revision);
    mgr.retire_revision(initial.revision + 5).unwrap();
    let revoked = mgr
        .revoke_profile_credential_if_revision("one", stale)
        .unwrap();
    assert!(revoked.revision > initial.revision + 5);
    let mgr = f.open();
    assert!(matches!(
        mgr.save_profile_secret_if_revision("one", RedactedSecret::new(NEXT), stale),
        Err(HarnessConnectionError::EndpointChangedRebindRequired { .. })
    ));
    assert!(matches!(
        mgr.upsert_profile_if_revision(keyed_spec("one", "One", URL, Some(NEXT)), stale),
        Err(HarnessConnectionError::EndpointChangedRebindRequired { .. })
    ));
    assert!(mgr.get_profile("one").unwrap().credential_revoked);
    let confirmed = Some(revoked.revision);
    mgr.delete_profile_if_revision("one", confirmed).unwrap();
    let new = mgr
        .upsert_profile(keyed_spec("one", "One", URL, Some(NEXT)))
        .unwrap();
    assert!(matches!(
        mgr.delete_profile_if_revision("one", confirmed),
        Err(HarnessConnectionError::EndpointChangedRebindRequired { .. })
    ));
    assert!(matches!(
        mgr.revoke_profile_credential_if_revision("one", confirmed),
        Err(HarnessConnectionError::EndpointChangedRebindRequired { .. })
    ));
    check_key(&f.open(), &new, NEXT);
}
