use std::sync::Arc;

use super::secret_tests::{keyed_spec, plan_for};
use super::*;
use crate::agents::driver::harness::credentials::{
    HarnessCredentialResolver, InstanceSecretHarnessResolver, RedactedSecret,
};
use crate::credentials::{
    INSTANCE_ENV_DEV_SERVICE, InstanceSecrets, MemoryBackend, default_connection_binding_service,
};
use crate::testing::TempDir;

const SENTINEL_KEY: &str = "sk-ant-harness-secret-9988776655";
const SECOND_KEY: &str = "sk-ant-harness-rotated-1122334455";

#[test]
fn stale_acl_on_harness_secret_recovers_on_explicit_save_while_reads_stay_read_only() {
    let dir = TempDir::new();
    let db_path = dir.path().join("orbyn.sqlite3");
    let backend = Arc::new(MemoryBackend::default());
    let store = Arc::new(Store::open(&db_path, "epoch-acl").expect("open store"));
    let secrets = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
    let resolver = Arc::new(InstanceSecretHarnessResolver::new(secrets.clone()));
    let mgr = HarnessConnectionsManager::new(Arc::clone(&store), resolver.clone());

    let created = mgr
        .upsert_profile(keyed_spec(
            "acl-profile",
            "ACL Profile",
            "https://api.openai.com/v1",
            Some(SENTINEL_KEY),
        ))
        .expect("create initial profile");
    let plan = plan_for(&created);

    let instance_id = "harness:acl-profile";
    let index_account = format!("{instance_id}/__keys__");
    let value_account = format!("{instance_id}/API_KEY");
    let binding_service = default_connection_binding_service();

    // Simulate a rebuild whose signature no longer matches the ACL on the saved items.
    backend.deny_item_access(INSTANCE_ENV_DEV_SERVICE, &index_account);
    backend.deny_item_access(INSTANCE_ENV_DEV_SERVICE, &value_account);
    backend.deny_item_access(binding_service, instance_id);

    // Fresh process / startup hydration and reads must stay strictly read-only.
    let resolver_restarted = Arc::new(InstanceSecretHarnessResolver::new(secrets.clone()));
    let mgr_restarted =
        HarnessConnectionsManager::new(Arc::clone(&store), resolver_restarted.clone());
    assert_eq!(mgr_restarted.hydrate_bound_credentials().unwrap(), 0);
    let listed = mgr_restarted.list_profiles().unwrap();
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].has_credential);
    assert!(
        !mgr_restarted
            .get_profile("acl-profile")
            .unwrap()
            .has_credential
    );
    assert!(backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &index_account));
    assert!(backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &value_account));
    assert!(backend.is_item_acl_denied(binding_service, instance_id));
    assert_eq!(
        backend.bytes(INSTANCE_ENV_DEV_SERVICE, &value_account),
        Some(SENTINEL_KEY.as_bytes().to_vec())
    );

    // Explicit save replaces the stale ACL items cleanly and rebinds the credential.
    let saved = mgr_restarted
        .save_profile_secret("acl-profile", RedactedSecret::new(SECOND_KEY))
        .expect("explicit save should recover stale ACL");
    assert!(saved.has_credential);
    assert!(saved.is_usable());
    assert!(!backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &index_account));
    assert!(!backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &value_account));
    assert!(!backend.is_item_acl_denied(binding_service, instance_id));
    assert_eq!(
        resolver_restarted.resolve(&plan).unwrap().unwrap().expose(),
        SECOND_KEY
    );
}

#[test]
fn locked_keychain_vs_unrecoverable_access_denied_on_harness_save_fail_closed_without_leaking() {
    let dir = TempDir::new();
    let db_path = dir.path().join("orbyn.sqlite3");
    let backend = Arc::new(MemoryBackend::default());
    let store = Arc::new(Store::open(&db_path, "epoch-locked").expect("open store"));
    let secrets = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
    let resolver = Arc::new(InstanceSecretHarnessResolver::new(secrets.clone()));
    let mgr = HarnessConnectionsManager::new(Arc::clone(&store), resolver);

    mgr.upsert_profile(keyed_spec(
        "locked-profile",
        "Locked Profile",
        "https://api.openai.com/v1",
        Some(SENTINEL_KEY),
    ))
    .expect("create initial profile");
    let value_account = "harness:locked-profile/API_KEY";
    let attempted_secret = "sk-locked-save-secret-never-leak";

    // Genuinely locked keychain fails closed with CredentialBlocked and deletes nothing.
    backend.fail_with(Some(crate::credentials::Failure::Blocked));
    let blocked_err = mgr
        .save_profile_secret("locked-profile", RedactedSecret::new(attempted_secret))
        .unwrap_err();
    assert_eq!(blocked_err, HarnessConnectionError::CredentialBlocked);
    assert!(!blocked_err.to_string().contains(attempted_secret));

    // Unrecoverable AccessDenied maps to KeychainAccessDenied and never leaks the secret.
    backend.fail_with(Some(crate::credentials::Failure::AccessDenied));
    let denied_err = mgr
        .save_profile_secret("locked-profile", RedactedSecret::new(attempted_secret))
        .unwrap_err();
    assert_eq!(denied_err, HarnessConnectionError::KeychainAccessDenied);
    assert!(!denied_err.to_string().contains(attempted_secret));
    assert!(!format!("{denied_err:?}").contains(attempted_secret));

    // Original item remains intact once unlocked.
    backend.fail_with(None);
    assert_eq!(
        backend.bytes(INSTANCE_ENV_DEV_SERVICE, value_account),
        Some(SENTINEL_KEY.as_bytes().to_vec())
    );
}
