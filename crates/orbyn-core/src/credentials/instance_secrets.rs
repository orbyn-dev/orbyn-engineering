//! Write-only per-instance secret environment variables in the OS keychain.
//!
//! Stored under a dedicated keychain service (`app.orbyn.engineering.instance-env`, with a `.dev`
//! twin), keyed by `<instance_id>/<KEY>`. A key-name index (`<instance_id>/__keys__`) stores key
//! names ONLY — never values — so `list_keys(instance_id)` works reliably across restarts.
//!
//! Security invariants:
//! - Keychain only (no SQLite rows, no files, no fallback store).
//! - Write-only: API responses and status return key names only, never values.
//! - Zero secret values in logs, error messages, or `Debug` output.
//! - `take_for_spawn` returns [`SpawnSecret`] values backed by `Zeroizing<String>` that zeroize
//!   on drop and print nothing in `Debug`.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::SpawnSecret;
use super::backend::{self, Failure, SecretBackend};
use super::env_sets::{KeyProblem, MAX_VALUE_BYTES, check_key_name};
use super::{ConnectionBindings, binding_allows, default_connection_binding_service};
use crate::agents::engines::instances::valid_instance_id;

/// The keychain service of a development or unsigned build.
pub const INSTANCE_ENV_DEV_SERVICE: &str = "app.orbyn.engineering.instance-env.dev";

/// The keychain service of a release build.
pub const INSTANCE_ENV_RELEASE_SERVICE: &str = "app.orbyn.engineering.instance-env";

/// The service this build uses.
pub const fn default_instance_env_service() -> &'static str {
    if cfg!(debug_assertions) {
        INSTANCE_ENV_DEV_SERVICE
    } else {
        INSTANCE_ENV_RELEASE_SERVICE
    }
}

/// Maximum number of secret environment variables per provider instance.
pub const MAX_INSTANCE_SECRETS: usize = 32;

/// Reserved lowercase account suffix for the key-name index. Lowercase cannot collide with any
/// valid env key name (`[A-Z_][A-Z0-9_]{0,127}`).
const INDEX_SUFFIX: &str = "__keys__";

/// Public status of an instance's secret environment variables: availability and key names only.
/// NEVER carries secret values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceSecretStatus {
    pub available: bool,
    pub keys: Vec<String>,
}

/// Why an instance-secret call failed. No variant carries any secret value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InstanceSecretError {
    #[error("invalid provider instance id")]
    InvalidInstanceId,
    #[error("invalid environment variable name")]
    InvalidKey,
    #[error("this environment variable name is not allowed")]
    RefusedKey,
    #[error("the secret value is empty, too long, or contains a NUL byte")]
    InvalidValue,
    #[error("too many secrets saved for this instance")]
    TooManyKeys,
    #[error("there is no usable keychain here")]
    Unavailable,
    #[error("the keychain refused for now")]
    Blocked,
    #[error("{}", super::KEYCHAIN_ACCESS_DENIED_MESSAGE)]
    KeychainAccessDenied,
    #[error("the keychain failed")]
    Failed,
}

fn map_failure(failure: Failure) -> InstanceSecretError {
    match failure {
        Failure::Unusable => InstanceSecretError::Unavailable,
        Failure::Blocked => InstanceSecretError::Blocked,
        Failure::AccessDenied => InstanceSecretError::KeychainAccessDenied,
        Failure::Other => InstanceSecretError::Failed,
    }
}

/// Prefix reserving harness-managed keychain slots (`harness:{profile_id}`).
pub const HARNESS_SECRET_INSTANCE_PREFIX: &str = "harness:";

/// Returns `true` when `profile_id` is safe for a harness keychain account
/// (`[A-Za-z0-9][A-Za-z0-9._-]{0,63}` without `..`).
pub fn valid_harness_profile_id(profile_id: &str) -> bool {
    let mut chars = profile_id.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && profile_id.len() <= 64
        && !profile_id.contains("..")
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Accepts either a CLI provider instance ID or a reserved `harness:{profile_id}` slot.
pub(crate) fn valid_secret_instance_id(instance_id: &str) -> bool {
    if let Some(profile_id) = instance_id.strip_prefix(HARNESS_SECRET_INSTANCE_PREFIX) {
        valid_harness_profile_id(profile_id)
    } else {
        valid_instance_id(instance_id)
    }
}

fn check_instance_id(instance_id: &str) -> Result<(), InstanceSecretError> {
    if valid_secret_instance_id(instance_id) {
        Ok(())
    } else {
        Err(InstanceSecretError::InvalidInstanceId)
    }
}

fn check_env_key(key: &str) -> Result<(), InstanceSecretError> {
    match check_key_name(key) {
        Ok(()) => Ok(()),
        Err(KeyProblem::Malformed) => Err(InstanceSecretError::InvalidKey),
        Err(KeyProblem::Refused) => Err(InstanceSecretError::RefusedKey),
    }
}

/// Keychain-backed write-only store for per-instance secret environment variables.
#[derive(Clone)]
pub struct InstanceSecrets {
    backend: Arc<dyn SecretBackend>,
    service: String,
}

impl InstanceSecrets {
    pub fn new(backend: Arc<dyn SecretBackend>, service: impl Into<String>) -> Self {
        Self {
            backend,
            service: service.into(),
        }
    }

    /// The OS keychain; on platforms without one, every call reports unavailable.
    pub fn system(service: impl Into<String>) -> Self {
        Self::new(backend::system(), service)
    }

    fn value_account(instance_id: &str, key: &str) -> String {
        format!("{instance_id}/{key}")
    }

    fn index_account(instance_id: &str) -> String {
        format!("{instance_id}/{INDEX_SUFFIX}")
    }

    fn read_index(&self, instance_id: &str) -> Result<BTreeSet<String>, Failure> {
        let Some(bytes) = self
            .backend
            .get(&self.service, &Self::index_account(instance_id))?
        else {
            return Ok(BTreeSet::new());
        };
        let text = std::str::from_utf8(&bytes).map_err(|error| {
            tracing::warn!(%error, instance_id, "instance secret index is not valid UTF-8");
            Failure::Other
        })?;
        let raw = serde_json::from_str::<Vec<String>>(text).map_err(|error| {
            tracing::warn!(%error, instance_id, "instance secret index is not valid JSON");
            Failure::Other
        })?;
        let keys = raw
            .into_iter()
            .filter(|k| check_key_name(k).is_ok())
            .collect();
        Ok(keys)
    }

    fn write_index(
        &self,
        instance_id: &str,
        keys: &BTreeSet<String>,
    ) -> Result<(), InstanceSecretError> {
        let account = Self::index_account(instance_id);
        if keys.is_empty() {
            return self
                .backend
                .delete(&self.service, &account)
                .map_err(map_failure);
        }
        let ordered: Vec<&str> = keys.iter().map(String::as_str).collect();
        let bytes = serde_json::to_vec(&ordered).map_err(|_| InstanceSecretError::Failed)?;
        self.backend
            .set(&self.service, &account, &bytes)
            .map_err(map_failure)
    }

    /// Returns `{ available, keys }` for `instance_id`. Never returns secret values.
    pub fn list_keys(
        &self,
        instance_id: &str,
    ) -> Result<InstanceSecretStatus, InstanceSecretError> {
        check_instance_id(instance_id)?;
        match self.read_index(instance_id) {
            Ok(keys) => Ok(InstanceSecretStatus {
                available: true,
                keys: keys.into_iter().collect(),
            }),
            Err(Failure::Unusable) => Ok(InstanceSecretStatus {
                available: false,
                keys: Vec::new(),
            }),
            Err(failure) => Err(map_failure(failure)),
        }
    }

    /// Saves or replaces a secret env var for `instance_id` and returns updated key names.
    pub fn save(
        &self,
        instance_id: &str,
        key: &str,
        value: &str,
    ) -> Result<InstanceSecretStatus, InstanceSecretError> {
        check_instance_id(instance_id)?;
        check_env_key(key)?;
        if value.trim().is_empty() || value.len() > MAX_VALUE_BYTES || value.contains('\0') {
            return Err(InstanceSecretError::InvalidValue);
        }
        // If the index item's ACL refuses this build on an unlocked keychain, explicit save
        // proceeds with a fresh index so the new secret lands and replaces the stale index.
        // Never reset on Failure::Blocked (keychain locked) or any other failure.
        let mut keys = match self.read_index(instance_id) {
            Ok(keys) => keys,
            Err(Failure::AccessDenied) => BTreeSet::new(),
            Err(failure) => return Err(map_failure(failure)),
        };
        if !keys.contains(key) && keys.len() >= MAX_INSTANCE_SECRETS {
            return Err(InstanceSecretError::TooManyKeys);
        }
        self.backend
            .set(
                &self.service,
                &Self::value_account(instance_id, key),
                value.as_bytes(),
            )
            .map_err(map_failure)?;
        keys.insert(key.to_owned());
        self.write_index(instance_id, &keys)?;
        Ok(InstanceSecretStatus {
            available: true,
            keys: keys.into_iter().collect(),
        })
    }

    /// Removes a secret env var for `instance_id` and returns updated key names.
    pub fn remove(
        &self,
        instance_id: &str,
        key: &str,
    ) -> Result<InstanceSecretStatus, InstanceSecretError> {
        check_instance_id(instance_id)?;
        check_env_key(key)?;
        self.backend
            .delete(&self.service, &Self::value_account(instance_id, key))
            .map_err(map_failure)?;
        // If the index item's ACL refuses this build on an unlocked keychain, explicit removal
        // proceeds with a fresh empty index so the stale index entry is cleared/replaced cleanly.
        // Never reset on Failure::Blocked (keychain locked) or any other failure.
        let mut keys = match self.read_index(instance_id) {
            Ok(keys) => keys,
            Err(Failure::AccessDenied) => BTreeSet::new(),
            Err(failure) => return Err(map_failure(failure)),
        };
        keys.remove(key);
        self.write_index(instance_id, &keys)?;
        Ok(InstanceSecretStatus {
            available: true,
            keys: keys.into_iter().collect(),
        })
    }

    /// Returns all saved `(key, SpawnSecret)` pairs for spawning `instance_id`.
    /// Each [`SpawnSecret`] zeroizes on drop and hides its value in `Debug`.
    /// Returns an empty list if the keychain is unavailable, blocked, or has no keys.
    pub fn take_for_spawn(&self, instance_id: &str) -> Vec<(String, SpawnSecret)> {
        self.take_for_spawn_with(instance_id, |_| true)
    }

    /// Endpoint bindings for saved per-instance credentials, in their own keychain service.
    pub fn connection_bindings(&self) -> ConnectionBindings {
        ConnectionBindings::new(self.backend.clone(), default_connection_binding_service())
    }

    /// Returns saved `(key, SpawnSecret)` pairs whose persisted binding matches `endpoint` and
    /// names the key. A legacy credential with no binding is released only at the provider's
    /// default endpoint; at any other endpoint it is withheld until explicitly rebound.
    pub fn take_for_spawn_bound(
        &self,
        instance_id: &str,
        endpoint: Option<&str>,
    ) -> Vec<(String, SpawnSecret)> {
        if check_instance_id(instance_id).is_err() {
            return Vec::new();
        }
        let Ok(binding) = self.connection_bindings().get(instance_id) else {
            return Vec::new();
        };
        self.take_for_spawn_with(instance_id, |key| {
            binding_allows(binding.as_ref(), endpoint, key)
        })
    }

    /// Explicit import only, after checking the saved destination. Unlike
    /// best-effort spawn reads, propagate denial on either Keychain item.
    pub(crate) fn read_legacy_harness_key(
        &self,
        instance_id: &str,
    ) -> Result<Option<SpawnSecret>, InstanceSecretError> {
        check_instance_id(instance_id)?;
        if !instance_id.starts_with(HARNESS_SECRET_INSTANCE_PREFIX) {
            return Err(InstanceSecretError::InvalidInstanceId);
        }
        let key = "API_KEY";
        if !self
            .read_index(instance_id)
            .map_err(map_failure)?
            .contains(key)
        {
            return Ok(None);
        }
        let Some(bytes) = self
            .backend
            .get(&self.service, &Self::value_account(instance_id, key))
            .map_err(map_failure)?
        else {
            return Ok(None);
        };
        let value = std::str::from_utf8(&bytes).map_err(|_| InstanceSecretError::InvalidValue)?;
        Ok(Some(SpawnSecret::from_value("", value.to_owned())))
    }

    fn take_for_spawn_with(
        &self,
        instance_id: &str,
        allow: impl Fn(&str) -> bool,
    ) -> Vec<(String, SpawnSecret)> {
        if check_instance_id(instance_id).is_err() {
            return Vec::new();
        }
        let Ok(keys) = self.read_index(instance_id) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            if !allow(&key) {
                continue;
            }
            let Ok(Some(bytes)) = self
                .backend
                .get(&self.service, &Self::value_account(instance_id, &key))
            else {
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            if let Ok(value) = String::from_utf8(bytes.to_vec()) {
                out.push((key, SpawnSecret::from_value("", value)));
            }
        }
        out
    }
}

impl std::fmt::Debug for InstanceSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstanceSecrets")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::MemoryBackend;

    fn store() -> (InstanceSecrets, Arc<MemoryBackend>) {
        let backend = Arc::new(MemoryBackend::default());
        let secrets = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
        (secrets, backend)
    }

    #[test]
    fn save_list_remove_and_restart_persistence_never_expose_values() {
        let (secrets, backend) = store();
        let initial = secrets.list_keys("opencode-work").unwrap();
        assert_eq!(
            initial,
            InstanceSecretStatus {
                available: true,
                keys: vec![],
            }
        );

        let secret_val = "sk-live-very-secret-token-98765";
        let after_save = secrets
            .save("opencode-work", "OPENAI_API_KEY", secret_val)
            .unwrap();
        assert!(after_save.available);
        assert_eq!(after_save.keys, vec!["OPENAI_API_KEY"]);
        let serialized = serde_json::to_string(&after_save).unwrap();
        assert!(!serialized.contains(secret_val));

        // Simulate restart with a fresh InstanceSecrets handle over the same backend.
        let restarted = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
        let listed = restarted.list_keys("opencode-work").unwrap();
        assert_eq!(listed.keys, vec!["OPENAI_API_KEY"]);

        // Debug output on InstanceSecrets and SpawnSecret never prints secret values.
        assert!(!format!("{restarted:?}").contains(secret_val));
        let spawn = restarted.take_for_spawn("opencode-work");
        assert_eq!(spawn.len(), 1);
        assert_eq!(spawn[0].0, "OPENAI_API_KEY");
        assert_eq!(spawn[0].1.expose(), secret_val);
        assert!(!format!("{:?}", spawn[0].1).contains(secret_val));
        drop(spawn);

        let after_remove = restarted.remove("opencode-work", "OPENAI_API_KEY").unwrap();
        assert!(after_remove.keys.is_empty());
        assert!(restarted.take_for_spawn("opencode-work").is_empty());
    }

    #[test]
    fn rejects_invalid_ids_refused_keys_and_bad_values() {
        let (secrets, _backend) = store();
        assert_eq!(
            secrets.list_keys("../evil"),
            Err(InstanceSecretError::InvalidInstanceId)
        );
        assert_eq!(
            secrets.save("work", "lowercase", "val"),
            Err(InstanceSecretError::InvalidKey)
        );
        for refused in [
            "PATH",
            "HOME",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "ORBYN_TOKEN",
        ] {
            assert_eq!(
                secrets.save("work", refused, "val"),
                Err(InstanceSecretError::RefusedKey),
                "expected refused {refused}"
            );
        }
        assert_eq!(
            secrets.save("work", "OPENAI_API_KEY", ""),
            Err(InstanceSecretError::InvalidValue)
        );
        assert_eq!(
            secrets.save("work", "OPENAI_API_KEY", "   \t\n  "),
            Err(InstanceSecretError::InvalidValue)
        );
        assert_eq!(
            secrets.save("work", "OPENAI_API_KEY", "abc\0def"),
            Err(InstanceSecretError::InvalidValue)
        );
        let err = secrets
            .save("work", "OPENAI_API_KEY", &"x".repeat(MAX_VALUE_BYTES + 1))
            .unwrap_err();
        assert_eq!(err, InstanceSecretError::InvalidValue);
        assert!(!err.to_string().contains("xxx"));
    }

    #[test]
    fn unavailable_keychain_reports_unavailable_without_failing_list() {
        let (secrets, backend) = store();
        backend.fail_with(Some(Failure::Unusable));
        assert_eq!(
            secrets.list_keys("work").unwrap(),
            InstanceSecretStatus {
                available: false,
                keys: vec![],
            }
        );
        assert_eq!(
            secrets.save("work", "OPENAI_API_KEY", "sk-123"),
            Err(InstanceSecretError::Unavailable)
        );
        assert!(secrets.take_for_spawn("work").is_empty());
    }

    #[test]
    fn corrupt_index_returns_error_instead_of_silently_wiping_keys() {
        let (secrets, backend) = store();
        let account = InstanceSecrets::index_account("work");
        backend
            .set(INSTANCE_ENV_DEV_SERVICE, &account, &[0xFF, 0xFE])
            .unwrap();
        assert_eq!(secrets.list_keys("work"), Err(InstanceSecretError::Failed));
        assert_eq!(
            secrets.save("work", "OPENAI_API_KEY", "sk-123"),
            Err(InstanceSecretError::Failed)
        );
        backend
            .set(INSTANCE_ENV_DEV_SERVICE, &account, b"{corrupt")
            .unwrap();
        assert_eq!(secrets.list_keys("work"), Err(InstanceSecretError::Failed));
        assert_eq!(
            secrets.remove("work", "OPENAI_API_KEY"),
            Err(InstanceSecretError::Failed)
        );
    }

    #[test]
    fn stale_acl_item_recovers_on_explicit_save_and_stays_read_only_on_reads() {
        let (secrets, backend) = store();
        let instance_id = "harness:acl-test";
        let index_account = InstanceSecrets::index_account(instance_id);
        let value_account = InstanceSecrets::value_account(instance_id, "API_KEY");
        let old_secret = "sk-old-stale-acl-secret";
        let new_secret = "sk-new-recovered-secret";

        // Seed existing stale index and value items, then mark both as ACL-denied on reads.
        secrets.save(instance_id, "API_KEY", old_secret).unwrap();
        backend.deny_item_access(INSTANCE_ENV_DEV_SERVICE, &index_account);
        backend.deny_item_access(INSTANCE_ENV_DEV_SERVICE, &value_account);

        // Read paths must fail / return empty without deleting or mutating backend items.
        assert_eq!(
            secrets.list_keys(instance_id),
            Err(InstanceSecretError::KeychainAccessDenied)
        );
        assert!(secrets.take_for_spawn(instance_id).is_empty());
        assert!(backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &index_account));
        assert!(backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &value_account));
        assert_eq!(
            backend.bytes(INSTANCE_ENV_DEV_SERVICE, &value_account),
            Some(old_secret.as_bytes().to_vec())
        );

        // Explicit save replaces the stale ACL items cleanly and clears the stale ACL state.
        let saved = secrets.save(instance_id, "API_KEY", new_secret).unwrap();
        assert_eq!(
            saved,
            InstanceSecretStatus {
                available: true,
                keys: vec!["API_KEY".to_owned()],
            }
        );
        assert!(!backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &index_account));
        assert!(!backend.is_item_acl_denied(INSTANCE_ENV_DEV_SERVICE, &value_account));
        assert_eq!(
            secrets.list_keys(instance_id).unwrap().keys,
            vec!["API_KEY".to_owned()]
        );
        let spawn = secrets.take_for_spawn(instance_id);
        assert_eq!(spawn.len(), 1);
        assert_eq!(spawn[0].1.expose(), new_secret);
    }

    #[test]
    fn locked_keychain_fails_closed_on_save_and_deletes_nothing() {
        let (secrets, backend) = store();
        let instance_id = "harness:locked-test";
        let old_secret = "sk-keep-intact-when-locked";
        secrets.save(instance_id, "API_KEY", old_secret).unwrap();
        let index_account = InstanceSecrets::index_account(instance_id);
        let value_account = InstanceSecrets::value_account(instance_id, "API_KEY");

        backend.fail_with(Some(Failure::Blocked));
        let err = secrets
            .save(instance_id, "API_KEY", "sk-attempted-overwrite")
            .unwrap_err();
        assert_eq!(err, InstanceSecretError::Blocked);
        assert!(!err.to_string().contains("sk-attempted-overwrite"));

        backend.fail_with(None);
        assert_eq!(
            backend.bytes(INSTANCE_ENV_DEV_SERVICE, &value_account),
            Some(old_secret.as_bytes().to_vec())
        );
        assert!(
            backend
                .bytes(INSTANCE_ENV_DEV_SERVICE, &index_account)
                .is_some()
        );
    }

    #[test]
    fn unrecoverable_access_denied_never_leaks_secret_value() {
        let (secrets, backend) = store();
        let secret = "sk-top-secret-never-appear-in-errors";
        backend.fail_with(Some(Failure::AccessDenied));
        let err = secrets.save("work", "API_KEY", secret).unwrap_err();
        assert_eq!(err, InstanceSecretError::KeychainAccessDenied);
        assert!(!err.to_string().contains(secret));
        assert!(!format!("{err:?}").contains(secret));
    }
}
