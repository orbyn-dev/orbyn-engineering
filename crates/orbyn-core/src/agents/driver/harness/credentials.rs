//! Destination-bound credential resolution for direct harness provider profiles.
//!
//! Security invariants:
//! - Secrets are returned wrapped in [`RedactedSecret`] backed by `Zeroizing<String>`.
//! - `Debug` and `Display` on [`RedactedSecret`] always render `"[REDACTED]"`.
//! - No error variant or resolver `Debug` output carries secret material.
//! - Keyed credentials are released ONLY when `(credential_ref, normalized_route,
//!   profile_revision)` matches and the credential is not revoked.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::RwLock;

use orbyn_harness::{AdmittedProviderPlan, AuthMode, is_loopback_route};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::credentials::{Failure, InstanceSecrets, binding_allows};

/// Zeroized-on-drop secret wrapper that never prints its contents.
pub struct RedactedSecret(Zeroizing<String>);

impl RedactedSecret {
    /// Wraps a raw secret string so its bytes are zeroized when dropped.
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// Exposes the secret strictly for attaching an outbound HTTP auth header.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RedactedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for RedactedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Errors produced when resolving a credential for an [`AdmittedProviderPlan`].
///
/// No variant carries secret values.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CredentialError {
    #[error("credential is missing")]
    Missing,
    #[error("credential binding does not match the admitted route or profile revision")]
    BindingMismatch,
    #[error("credential has been revoked")]
    Revoked,
    #[error("unsupported authentication mode for the admitted route")]
    UnsupportedAuthMode,
    #[error("credential store unavailable: {0}")]
    StoreUnavailable(String),
}

/// Resolves destination-bound credentials for an admitted provider plan.
pub trait HarnessCredentialResolver: Send + Sync {
    /// Resolves the credential for `plan`.
    ///
    /// - Returns `Ok(None)` for [`AuthMode::NoneLocalTrusted`] on a validated
    ///   loopback route without touching any secret store.
    /// - Verifies revocation and destination/revision binding before releasing
    ///   any keyed secret.
    fn resolve(
        &self,
        plan: &AdmittedProviderPlan,
    ) -> Result<Option<RedactedSecret>, CredentialError>;

    /// Revokes `credential_ref` so subsequent resolutions fail closed with
    /// [`CredentialError::Revoked`].
    fn revoke_credential(&self, _credential_ref: &str) {}
}

/// Keychain-backed resolver reusing [`InstanceSecrets`] and its endpoint bindings.
///
/// Expects `credential_ref` in the form `"<instance_id>/<KEY>"`.
pub struct InstanceSecretHarnessResolver {
    secrets: InstanceSecrets,
    state: RwLock<InstanceBindingState>,
}

#[derive(Default)]
struct InstanceBindingState {
    bound_revisions: BTreeMap<String, u64>,
    revoked_refs: BTreeSet<String>,
}

impl InstanceSecretHarnessResolver {
    pub fn new(secrets: InstanceSecrets) -> Self {
        Self {
            secrets,
            state: RwLock::new(InstanceBindingState::default()),
        }
    }

    /// Records the confirmed profile revision for `credential_ref` and clears
    /// any previous revocation marker.
    pub fn bind_profile_revision(&self, credential_ref: impl Into<String>, profile_revision: u64) {
        if let Ok(mut guard) = self.state.write() {
            let key = credential_ref.into().trim().to_owned();
            guard.revoked_refs.remove(&key);
            guard.bound_revisions.insert(key, profile_revision);
        }
    }

    /// Invalidates the bound profile revision for `credential_ref` so stale plans
    /// fail closed until explicitly rebound.
    pub fn invalidate_revision_binding(&self, credential_ref: &str) {
        if let Ok(mut guard) = self.state.write() {
            guard.bound_revisions.remove(credential_ref.trim());
        }
    }

    /// Revokes `credential_ref` immediately so subsequent or mid-stream resolutions
    /// fail closed with [`CredentialError::Revoked`], and deletes the keychain item.
    pub fn revoke(&self, credential_ref: &str) {
        let trimmed = credential_ref.trim();
        if let Ok(mut guard) = self.state.write() {
            guard.revoked_refs.insert(trimmed.to_owned());
            guard.bound_revisions.remove(trimmed);
        }
        if let Some((instance_id, key)) = parse_credential_ref(trimmed) {
            let _ = self.secrets.remove(instance_id, key);
        }
    }

    fn verify_state_locked(
        &self,
        cred_ref: &str,
        expected_revision: u64,
    ) -> Result<(), CredentialError> {
        let guard = self
            .state
            .read()
            .map_err(|_| CredentialError::StoreUnavailable("binding lock poisoned".into()))?;
        if guard.revoked_refs.contains(cred_ref) {
            return Err(CredentialError::Revoked);
        }
        match guard.bound_revisions.get(cred_ref) {
            Some(&bound_rev) if bound_rev == expected_revision => Ok(()),
            _ => Err(CredentialError::BindingMismatch),
        }
    }
}

impl fmt::Debug for InstanceSecretHarnessResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstanceSecretHarnessResolver")
            .field("secrets", &self.secrets)
            .finish_non_exhaustive()
    }
}

impl HarnessCredentialResolver for InstanceSecretHarnessResolver {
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
                let (instance_id, key) =
                    parse_credential_ref(cred_ref).ok_or(CredentialError::Missing)?;

                self.verify_state_locked(cred_ref, plan.revision)?;

                let binding = self
                    .secrets
                    .connection_bindings()
                    .get(instance_id)
                    .map_err(map_keychain_failure)?
                    .ok_or(CredentialError::BindingMismatch)?;

                if !binding_allows(Some(&binding), Some(&plan.normalized_route), key) {
                    return Err(CredentialError::BindingMismatch);
                }

                let bound_secrets = self
                    .secrets
                    .take_for_spawn_bound(instance_id, Some(&plan.normalized_route));
                let secret = bound_secrets
                    .into_iter()
                    .find(|(k, _)| k == key)
                    .map(|(_, s)| RedactedSecret::new(s.expose().to_owned()))
                    .ok_or(CredentialError::Missing)?;

                // Re-verify revocation and revision binding immediately before
                // releasing the secret to eliminate TOCTOU races with `revoke`.
                self.verify_state_locked(cred_ref, plan.revision)?;

                Ok(Some(secret))
            }
        }
    }

    fn revoke_credential(&self, credential_ref: &str) {
        self.revoke(credential_ref);
    }
}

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

    fn revoke_credential(&self, credential_ref: &str) {
        self.revoke(credential_ref);
    }
}

fn resolve_local_trusted(
    plan: &AdmittedProviderPlan,
) -> Result<Option<RedactedSecret>, CredentialError> {
    if !is_loopback_route(&plan.normalized_route) {
        return Err(CredentialError::UnsupportedAuthMode);
    }
    Ok(None)
}

fn required_credential_ref(plan: &AdmittedProviderPlan) -> Result<&str, CredentialError> {
    plan.credential_ref
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .ok_or(CredentialError::Missing)
}

fn parse_credential_ref(credential_ref: &str) -> Option<(&str, &str)> {
    let (instance_id, key) = credential_ref.split_once('/')?;
    if instance_id.is_empty() || key.is_empty() || key.contains('/') {
        return None;
    }
    Some((instance_id, key))
}

fn map_keychain_failure(failure: Failure) -> CredentialError {
    match failure {
        Failure::Unusable => CredentialError::StoreUnavailable("keychain unavailable".into()),
        Failure::Blocked => CredentialError::StoreUnavailable("keychain blocked".into()),
        Failure::Other => CredentialError::StoreUnavailable("keychain error".into()),
    }
}
