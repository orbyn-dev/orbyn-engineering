//! Deterministic in-memory credential resolver for tests and offline fixtures.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::RwLock;

use orbyn_harness::{AdmittedProviderPlan, AuthMode};
use zeroize::Zeroizing;

use super::{
    CredentialError, HarnessCredentialResolver, RedactedSecret, parse_credential_ref,
    required_credential_ref, resolve_local_trusted, validate_secret_value,
};

struct MemoryCredentialEntry {
    normalized_route: String,
    profile_revision: u64,
    secret: Zeroizing<String>,
    revoked: bool,
    binding_invalidated: bool,
}

/// Deterministic in-memory credential resolver for tests and offline fixtures.
#[derive(Default)]
pub struct MemoryHarnessCredentialResolver {
    entries: RwLock<BTreeMap<String, MemoryCredentialEntry>>,
}

impl MemoryHarnessCredentialResolver {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces a destination-bound credential.
    pub fn put_bound(
        &self,
        credential_ref: impl Into<String>,
        normalized_route: impl Into<String>,
        profile_revision: u64,
        secret: impl Into<String>,
    ) {
        if let Ok(mut guard) = self.entries.write() {
            guard.insert(
                credential_ref.into().trim().to_owned(),
                MemoryCredentialEntry {
                    normalized_route: normalized_route.into(),
                    profile_revision,
                    secret: Zeroizing::new(secret.into()),
                    revoked: false,
                    binding_invalidated: false,
                },
            );
        }
    }

    /// Rebinds an existing non-revoked credential to a new route and revision.
    pub fn rebind(
        &self,
        credential_ref: &str,
        normalized_route: impl Into<String>,
        profile_revision: u64,
    ) -> bool {
        if let Ok(mut guard) = self.entries.write()
            && let Some(entry) = guard.get_mut(credential_ref.trim())
            && !entry.revoked
        {
            entry.normalized_route = normalized_route.into();
            entry.profile_revision = profile_revision;
            entry.binding_invalidated = false;
            return true;
        }
        false
    }

    /// Invalidates the current route/revision binding without deleting the key.
    pub fn invalidate_binding(&self, credential_ref: &str) {
        if let Ok(mut guard) = self.entries.write()
            && let Some(entry) = guard.get_mut(credential_ref.trim())
        {
            entry.binding_invalidated = true;
        }
    }

    /// Revokes the credential and immediately zeroizes its stored value.
    pub fn revoke(&self, credential_ref: &str) {
        if let Ok(mut guard) = self.entries.write()
            && let Some(entry) = guard.get_mut(credential_ref.trim())
        {
            entry.revoked = true;
            entry.secret = Zeroizing::new(String::new());
        }
    }

    /// Removes the credential entry completely.
    pub fn remove(&self, credential_ref: &str) {
        if let Ok(mut guard) = self.entries.write() {
            guard.remove(credential_ref.trim());
        }
    }
}

impl fmt::Debug for MemoryHarnessCredentialResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.read().map(|g| g.len()).unwrap_or(0);
        f.debug_struct("MemoryHarnessCredentialResolver")
            .field("entry_count", &count)
            .finish_non_exhaustive()
    }
}

impl HarnessCredentialResolver for MemoryHarnessCredentialResolver {
    fn resolve(
        &self,
        plan: &AdmittedProviderPlan,
    ) -> Result<Option<RedactedSecret>, CredentialError> {
        match plan.auth_mode {
            AuthMode::NoneLocalTrusted => resolve_local_trusted(plan),
            AuthMode::BearerKey | AuthMode::AnthropicApiKey => {
                let cred_ref = required_credential_ref(plan)?;
                if plan.normalized_route.trim().is_empty() {
                    return Err(CredentialError::BindingMismatch);
                }
                let guard = self.entries.read().map_err(|_| {
                    CredentialError::StoreUnavailable("memory store lock poisoned".into())
                })?;
                let entry = guard.get(cred_ref).ok_or(CredentialError::Missing)?;
                if entry.revoked {
                    return Err(CredentialError::Revoked);
                }
                if entry.binding_invalidated
                    || entry.normalized_route != plan.normalized_route
                    || entry.profile_revision != plan.revision
                {
                    return Err(CredentialError::BindingMismatch);
                }
                if entry.secret.is_empty() {
                    return Err(CredentialError::Missing);
                }
                Ok(Some(RedactedSecret::new(entry.secret.as_str().to_owned())))
            }
        }
    }

    fn save_bound_secret(
        &self,
        credential_ref: &str,
        normalized_route: &str,
        profile_revision: u64,
        secret: &RedactedSecret,
    ) -> Result<(), CredentialError> {
        let trimmed = credential_ref.trim();
        if parse_credential_ref(trimmed).is_none() {
            return Err(CredentialError::Missing);
        }
        if normalized_route.trim().is_empty() {
            return Err(CredentialError::BindingMismatch);
        }
        validate_secret_value(secret.expose())?;
        self.put_bound(
            trimmed,
            normalized_route,
            profile_revision,
            secret.expose().trim().to_owned(),
        );
        Ok(())
    }

    fn bind_revision_if_route_matches(
        &self,
        credential_ref: &str,
        normalized_route: &str,
        profile_revision: u64,
    ) -> Result<bool, CredentialError> {
        if normalized_route.trim().is_empty() {
            return Ok(false);
        }
        let mut guard = self
            .entries
            .write()
            .map_err(|_| CredentialError::StoreUnavailable("memory store lock poisoned".into()))?;
        let Some(entry) = guard.get_mut(credential_ref.trim()) else {
            return Ok(false);
        };
        if entry.revoked
            || entry.binding_invalidated
            || entry.secret.is_empty()
            || entry.normalized_route != normalized_route
        {
            return Ok(false);
        }
        entry.profile_revision = profile_revision;
        Ok(true)
    }

    fn has_bound_credential(
        &self,
        credential_ref: &str,
        normalized_route: &str,
        profile_revision: u64,
    ) -> bool {
        self.entries
            .read()
            .ok()
            .and_then(|guard| {
                guard.get(credential_ref.trim()).map(|entry| {
                    !entry.revoked
                        && !entry.binding_invalidated
                        && !entry.secret.is_empty()
                        && entry.normalized_route == normalized_route
                        && entry.profile_revision == profile_revision
                })
            })
            .unwrap_or(false)
    }

    fn invalidate_credential_binding(&self, credential_ref: &str) {
        self.invalidate_binding(credential_ref);
    }

    fn revoke_credential(&self, credential_ref: &str) {
        self.revoke(credential_ref);
    }

    fn delete_credential(&self, credential_ref: &str) {
        self.revoke(credential_ref);
    }
}
