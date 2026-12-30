//! Only canonical Harness slots live in this service profile's auth.json.
//! The settings database selects the committed revision. Between the two writes
//! the file can contain both revisions, so either database outcome is usable.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use orbyn_harness::{AdmittedProviderPlan, AuthMode};
use serde::{Deserialize, Serialize, Serializer};
use zeroize::Zeroizing;

use super::{
    CredentialError, HarnessCredentialResolver, InstanceSecretHarnessResolver, RedactedSecret,
    file, harness_profile_id_from_credential_ref, map_instance_secret_error, map_keychain_failure,
    parse_credential_ref, required_credential_ref, resolve_local_trusted, validate_secret_value,
};
use crate::credentials::{InstanceSecrets, binding_allows};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialStatus {
    Available,
    Missing,
    Legacy,
    BindingMismatch,
    Revoked,
    Unavailable,
    Damaged,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Store {
    version: u32,
    keys: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    slot: String,
    route: String,
    revision: u64,
    auth: AuthMode,
    #[serde(serialize_with = "write_secret")]
    secret: RedactedSecret,
}

// Keep Serialize off RedactedSecret. Only the private on-disk schema can write it.
fn write_secret<S: Serializer>(secret: &RedactedSecret, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(secret.expose())
}

fn managed(slot: &str) -> bool {
    harness_profile_id_from_credential_ref(slot).is_some()
}

impl Store {
    fn decode(bytes: Option<&[u8]>) -> Result<Self, CredentialError> {
        let Some(bytes) = bytes else {
            return Ok(Self {
                version: 1,
                keys: Vec::new(),
            });
        };
        let store: Self = serde_json::from_slice(bytes).map_err(|_| CredentialError::Damaged)?;
        let mut seen = BTreeSet::new();
        if store.version != 1
            || store.keys.iter().any(|k| {
                !managed(&k.slot)
                    || k.slot.trim() != k.slot
                    || k.route.trim().is_empty()
                    || k.auth == AuthMode::NoneLocalTrusted
                    || k.revision == 0
                    || !seen.insert((&k.slot, k.revision))
                    || validate_secret_value(k.secret.expose()).is_err()
            })
        {
            return Err(CredentialError::Damaged);
        }
        Ok(store)
    }

    fn take(self, slot: &str, revision: u64) -> Result<Entry, CredentialError> {
        let mut error = CredentialError::Missing;
        for key in self.keys {
            if key.slot == slot {
                if key.revision == revision {
                    return Ok(key);
                }
                error = CredentialError::BindingMismatch;
            }
        }
        Err(error)
    }
}

pub struct LocalHarnessCredentialResolver {
    path: PathBuf,
    // Reuse the revision/revocation guard. Only external references and
    // explicitly requested migrations may use the underlying keychain.
    external: InstanceSecretHarnessResolver,
}

impl LocalHarnessCredentialResolver {
    pub fn new(data_dir: &Path, secrets: InstanceSecrets) -> Self {
        Self {
            path: data_dir.join("harness").join("auth.json"),
            external: InstanceSecretHarnessResolver::new(secrets),
        }
    }

    fn load(&self, slot: &str, revision: u64) -> Result<Entry, CredentialError> {
        let bytes = file::read(&self.path)?.map(Zeroizing::new);
        Store::decode(bytes.as_ref().map(|v| v.as_slice()))?.take(slot, revision)
    }

    fn update(
        &self,
        change: impl FnOnce(&mut Vec<Entry>) -> Result<(), CredentialError>,
    ) -> Result<(), CredentialError> {
        file::update(&self.path, |bytes| {
            let mut store = Store::decode(bytes)?;
            change(&mut store.keys)?;
            Ok((
                serde_json::to_vec(&store).map_err(|_| CredentialError::Damaged)?,
                (),
            ))
        })
    }

    fn bound(
        &self,
        slot: &str,
        route: &str,
        revision: u64,
        auth: Option<AuthMode>,
    ) -> Result<RedactedSecret, CredentialError> {
        let key = self.load(slot, revision)?;
        if key.route != route || auth.is_some_and(|a| key.auth != a) {
            return Err(CredentialError::BindingMismatch);
        }
        self.external.verify_state_locked(slot, revision)?;
        Ok(key.secret)
    }
}

impl HarnessCredentialResolver for LocalHarnessCredentialResolver {
    fn uses_local_store(&self) -> bool {
        true
    }

    fn resolve(
        &self,
        plan: &AdmittedProviderPlan,
    ) -> Result<Option<RedactedSecret>, CredentialError> {
        if plan.auth_mode == AuthMode::NoneLocalTrusted {
            return resolve_local_trusted(plan);
        }
        let slot = required_credential_ref(plan)?;
        let Some(owner) = harness_profile_id_from_credential_ref(slot) else {
            return self.external.resolve(plan);
        };
        if owner != plan.profile_id {
            return Err(CredentialError::BindingMismatch);
        }
        self.bound(
            slot,
            &plan.normalized_route,
            plan.revision,
            Some(plan.auth_mode),
        )
        .map(Some)
    }

    fn stage_secret(
        &self,
        slot: &str,
        route: &str,
        revision: u64,
        auth: AuthMode,
        secret: &RedactedSecret,
    ) -> Result<(), CredentialError> {
        let slot = slot.trim();
        if !managed(slot) {
            return self
                .external
                .save_bound_secret(slot, route, revision, secret);
        }
        if route.trim().is_empty() || revision == 0 || auth == AuthMode::NoneLocalTrusted {
            return Err(CredentialError::BindingMismatch);
        }
        validate_secret_value(secret.expose())?;
        self.update(|keys| {
            if keys
                .iter()
                .any(|k| k.slot == slot && k.revision == revision)
            {
                return Err(CredentialError::BindingMismatch);
            }
            keys.push(Entry {
                slot: slot.into(),
                route: route.into(),
                revision,
                auth,
                secret: RedactedSecret::new(secret.expose().trim().to_owned()),
            });
            Ok(())
        })?;
        let key = self.load(slot, revision)?;
        if key.route != route || key.auth != auth || key.secret.expose() != secret.expose().trim() {
            return Err(CredentialError::Damaged);
        }
        Ok(())
    }

    fn finish_secret(
        &self,
        slot: &str,
        revision: u64,
        committed: bool,
    ) -> Result<(), CredentialError> {
        let slot = slot.trim();
        if !managed(slot) {
            return self.external.finish_secret(slot, revision, committed);
        }
        if committed {
            // Even if obsolete-key cleanup fails, the old plan must stop working.
            self.external.bind_profile_revision(slot, revision);
        }
        self.update(|keys| {
            if committed
                && !keys
                    .iter()
                    .any(|k| k.slot == slot && k.revision == revision)
            {
                return Err(CredentialError::Missing);
            }
            keys.retain(|k| k.slot != slot || (k.revision == revision) == committed);
            Ok(())
        })
    }

    fn bind_revision_if_route_matches(
        &self,
        slot: &str,
        route: &str,
        revision: u64,
    ) -> Result<bool, CredentialError> {
        let slot = slot.trim();
        if !managed(slot) {
            return self
                .external
                .bind_revision_if_route_matches(slot, route, revision);
        }
        match self.load(slot, revision) {
            Ok(key) if key.route == route => {
                let mut state = self.external.state.write().map_err(|_| {
                    CredentialError::StoreUnavailable("binding lock poisoned".into())
                })?;
                if state.revoked_refs.contains(slot) {
                    return Ok(false);
                }
                state.bound_revisions.insert(slot.into(), revision);
                Ok(true)
            }
            Ok(_) | Err(CredentialError::Missing | CredentialError::BindingMismatch) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn has_bound_credential(&self, slot: &str, route: &str, revision: u64) -> bool {
        let slot = slot.trim();
        if !managed(slot) {
            return self.external.has_bound_credential(slot, route, revision);
        }
        self.bound(slot, route, revision, None).is_ok()
    }

    fn credential_status(
        &self,
        slot: &str,
        route: &str,
        revision: u64,
        auth: AuthMode,
    ) -> CredentialStatus {
        let slot = slot.trim();
        if !managed(slot) {
            return self.external.credential_status(slot, route, revision, auth);
        }
        match self.bound(slot, route, revision, Some(auth)) {
            Ok(_) => CredentialStatus::Available,
            Err(CredentialError::Missing) => CredentialStatus::Missing,
            Err(CredentialError::BindingMismatch) => CredentialStatus::BindingMismatch,
            Err(CredentialError::Revoked) => CredentialStatus::Revoked,
            Err(CredentialError::Damaged) => CredentialStatus::Damaged,
            Err(_) => CredentialStatus::Unavailable,
        }
    }

    fn invalidate_credential_binding(&self, slot: &str) {
        if managed(slot) {
            self.external.revoke(slot);
        } else {
            self.external.invalidate_credential_binding(slot);
        }
    }

    fn revoke_credential(&self, slot: &str) {
        self.external.revoke(slot);
    }

    fn delete_checked(&self, slot: &str) -> Result<(), CredentialError> {
        let slot = slot.trim();
        if !managed(slot) {
            return self.external.delete_checked(slot);
        }
        self.external.revoke(slot);
        self.update(|keys| {
            keys.retain(|key| key.slot != slot);
            Ok(())
        })
    }

    fn delete_credential(&self, slot: &str) {
        if self.delete_checked(slot).is_err() {
            tracing::warn!("failed to clean up revoked Harness credential");
        }
    }

    fn legacy_secret(&self, slot: &str, route: &str) -> Result<RedactedSecret, CredentialError> {
        let (instance, name) = legacy_slot(slot)?;
        let secrets = &self.external.secrets;
        let binding = secrets
            .connection_bindings()
            .get(instance)
            .map_err(map_keychain_failure)?
            .ok_or(CredentialError::BindingMismatch)?;
        if route.trim().is_empty() || !binding_allows(Some(&binding), Some(route), name) {
            return Err(CredentialError::BindingMismatch);
        }
        secrets
            .read_legacy_harness_key(instance)
            .map_err(map_instance_secret_error)?
            .map(|value| RedactedSecret::new(value.expose().to_owned()))
            .ok_or(CredentialError::Missing)
    }

    fn remove_legacy(&self, slot: &str) -> Result<(), CredentialError> {
        let (instance, name) = legacy_slot(slot)?;
        let secrets = &self.external.secrets;
        secrets
            .remove(instance, name)
            .map_err(map_instance_secret_error)?;
        secrets
            .connection_bindings()
            .clear(instance)
            .map_err(map_keychain_failure)
    }
}

fn legacy_slot(slot: &str) -> Result<(&str, &str), CredentialError> {
    parse_credential_ref(slot.trim())
        .filter(|_| managed(slot))
        .ok_or(CredentialError::BindingMismatch)
}
