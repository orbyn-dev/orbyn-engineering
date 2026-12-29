//! Destination-bound credential resolution for direct harness provider profiles.
//!
//! Security invariants:
//! - Secrets are returned wrapped in [`RedactedSecret`] backed by `Zeroizing<String>`.
//! - `Debug` and `Display` on [`RedactedSecret`] always render `"[REDACTED]"`.
//! - No error variant or resolver `Debug` output carries secret material.
//! - Keyed credentials are released ONLY when `(credential_ref, normalized_route,
//!   profile_revision)` matches and the credential is not revoked.

mod dispatch;
mod file;
mod local;
mod memory;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::RwLock;

pub use dispatch::resolve_for_dispatch;
pub use local::{CredentialStatus, LocalHarnessCredentialResolver};
pub use memory::MemoryHarnessCredentialResolver;

use orbyn_harness::{AdmittedProviderPlan, AuthMode, is_loopback_route};
use serde::{Deserialize, Deserializer};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::credentials::{
    Failure, HARNESS_SECRET_INSTANCE_PREFIX, InstanceSecretError, InstanceSecrets,
    KEYCHAIN_ACCESS_DENIED_MESSAGE, MAX_VALUE_BYTES, binding_allows, valid_harness_profile_id,
};

/// Canonical key name for harness-managed API keys (`harness:{profile_id}/API_KEY`).
pub const HARNESS_SECRET_KEY: &str = "API_KEY";

/// Returns the canonical harness-managed credential reference (`harness:{profile_id}/API_KEY`)
/// when `profile_id` is a valid harness profile identifier.
pub fn canonical_harness_credential_ref(profile_id: &str) -> Option<String> {
    let trimmed = profile_id.trim();
    valid_harness_profile_id(trimmed)
        .then(|| format!("{HARNESS_SECRET_INSTANCE_PREFIX}{trimmed}/{HARNESS_SECRET_KEY}"))
}

/// Returns the owning `profile_id` when `credential_ref` names a canonical
/// harness-managed slot (`harness:{profile_id}/API_KEY`).
pub fn harness_profile_id_from_credential_ref(credential_ref: &str) -> Option<&str> {
    let (instance_id, key) = parse_credential_ref(credential_ref.trim())?;
    if key != HARNESS_SECRET_KEY {
        return None;
    }
    instance_id
        .strip_prefix(HARNESS_SECRET_INSTANCE_PREFIX)
        .filter(|id| valid_harness_profile_id(id))
}

/// Returns `true` when `credential_ref` names a harness-managed slot
/// (`harness:{profile_id}/API_KEY`).
pub fn is_harness_managed_credential_ref(credential_ref: &str) -> bool {
    harness_profile_id_from_credential_ref(credential_ref).is_some()
}

/// Validates a raw API key without ever including the key value in errors.
pub fn validate_secret_value(value: &str) -> Result<(), CredentialError> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_VALUE_BYTES
        || value.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
    {
        return Err(CredentialError::InvalidSecret);
    }
    Ok(())
}

/// Zeroized-on-drop secret wrapper that never prints or serializes its contents.
#[derive(Clone)]
pub struct RedactedSecret(Zeroizing<String>);

impl<'de> Deserialize<'de> for RedactedSecret {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(Self::new)
    }
}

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
    #[error("credential value is empty, too long, or contains invalid characters")]
    InvalidSecret,
    #[error("credential store blocked: {0}")]
    Blocked(String),
    #[error("credential store access denied: {0}")]
    AccessDenied(String),
    #[error("the local Harness credential file is damaged or unsupported")]
    Damaged,
    #[error("the local Harness credential file was replaced but could not be synced")]
    PublicationUncertain,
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

    /// Local keys use a separate file and need a unique staged revision.
    fn uses_local_store(&self) -> bool {
        false
    }

    /// Stage an unused revision while the previous profile is still committed.
    fn stage_secret(
        &self,
        credential_ref: &str,
        route: &str,
        revision: u64,
        _auth: AuthMode,
        secret: &RedactedSecret,
    ) -> Result<(), CredentialError> {
        self.save_bound_secret(credential_ref, route, revision, secret)
    }

    /// Publish or discard a staged key after persisting the profile.
    fn finish_secret(
        &self,
        credential_ref: &str,
        _revision: u64,
        committed: bool,
    ) -> Result<(), CredentialError> {
        if !committed {
            self.invalidate_credential_binding(credential_ref);
        }
        Ok(())
    }

    fn credential_status(
        &self,
        credential_ref: &str,
        route: &str,
        revision: u64,
        _auth: AuthMode,
    ) -> CredentialStatus {
        if self.has_bound_credential(credential_ref, route, revision) {
            CredentialStatus::Available
        } else {
            CredentialStatus::Missing
        }
    }

    /// Explicit import only. Never use a legacy key as a fallback.
    fn legacy_secret(
        &self,
        _credential_ref: &str,
        _route: &str,
    ) -> Result<RedactedSecret, CredentialError> {
        Err(CredentialError::Missing)
    }

    fn remove_legacy(&self, _credential_ref: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Missing)
    }

    fn delete_checked(&self, credential_ref: &str) -> Result<(), CredentialError> {
        self.delete_credential(credential_ref);
        Ok(())
    }

    /// Atomically persists `secret` under `credential_ref`, binds it to
    /// `normalized_route` and `profile_revision`, and clears any prior revocation.
    fn save_bound_secret(
        &self,
        _credential_ref: &str,
        _normalized_route: &str,
        _profile_revision: u64,
        _secret: &RedactedSecret,
    ) -> Result<(), CredentialError> {
        Err(CredentialError::StoreUnavailable(
            "credential store is read-only".into(),
        ))
    }

    /// Binds `profile_revision` when a persisted secret and matching
    /// binding for `normalized_route` already exist (used on startup
    /// hydration and non-route edits). Returns `Ok(true)` if bound.
    fn bind_revision_if_route_matches(
        &self,
        _credential_ref: &str,
        _normalized_route: &str,
        _profile_revision: u64,
    ) -> Result<bool, CredentialError> {
        Ok(false)
    }

    /// Safe metadata check: returns `true` only when a non-revoked credential is
    /// stored and bound to `(normalized_route, profile_revision)`. Never returns
    /// secret bytes.
    fn has_bound_credential(
        &self,
        _credential_ref: &str,
        _normalized_route: &str,
        _profile_revision: u64,
    ) -> bool {
        false
    }

    /// Invalidates the in-memory revision binding for `credential_ref` so stale
    /// plans fail closed until rebound (for example after an endpoint URL change).
    fn invalidate_credential_binding(&self, _credential_ref: &str) {}

    /// Revokes `credential_ref` so subsequent resolutions fail closed with
    /// [`CredentialError::Revoked`].
    fn revoke_credential(&self, _credential_ref: &str) {}

    /// Permanently revokes and deletes a harness-managed credential and its
    /// route binding (used on profile deletion).
    fn delete_credential(&self, credential_ref: &str) {
        self.revoke_credential(credential_ref);
    }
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
    /// fail closed until explicitly rebound. For harness-managed slots, also clears
    /// the persisted `connection_binding` so a route revert (A -> B -> A) or restart
    /// never silently rebinds an old key.
    pub fn invalidate_revision_binding(&self, credential_ref: &str) {
        let trimmed = credential_ref.trim();
        if let Ok(mut guard) = self.state.write() {
            guard.bound_revisions.remove(trimmed);
        }
        if is_harness_managed_credential_ref(trimmed)
            && let Some((instance_id, _)) = parse_credential_ref(trimmed)
        {
            let _ = self.secrets.connection_bindings().clear(instance_id);
        }
    }

    /// Revokes `credential_ref` in memory so subsequent or mid-stream resolutions
    /// fail closed with [`CredentialError::Revoked`]. Never deletes external CLI
    /// instance secrets from the keychain; owned harness secrets are removed via
    /// [`HarnessCredentialResolver::delete_credential`].
    pub fn revoke(&self, credential_ref: &str) {
        let trimmed = credential_ref.trim();
        if let Ok(mut guard) = self.state.write() {
            guard.revoked_refs.insert(trimmed.to_owned());
            guard.bound_revisions.remove(trimmed);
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

    fn save_bound_secret(
        &self,
        credential_ref: &str,
        normalized_route: &str,
        profile_revision: u64,
        secret: &RedactedSecret,
    ) -> Result<(), CredentialError> {
        let trimmed = credential_ref.trim();
        let (instance_id, key) = parse_credential_ref(trimmed).ok_or(CredentialError::Missing)?;
        if normalized_route.trim().is_empty() {
            return Err(CredentialError::BindingMismatch);
        }
        validate_secret_value(secret.expose())?;
        let cleaned_secret = secret.expose().trim();
        self.secrets
            .save(instance_id, key, cleaned_secret)
            .map_err(map_instance_secret_error)?;
        if let Err(failure) = self.secrets.connection_bindings().set(
            instance_id,
            Some(normalized_route),
            &[key.to_owned()],
        ) {
            let _ = self.secrets.remove(instance_id, key);
            return Err(map_keychain_failure(failure));
        }
        self.bind_profile_revision(trimmed, profile_revision);
        Ok(())
    }

    fn bind_revision_if_route_matches(
        &self,
        credential_ref: &str,
        normalized_route: &str,
        profile_revision: u64,
    ) -> Result<bool, CredentialError> {
        let trimmed = credential_ref.trim();
        if normalized_route.trim().is_empty() {
            return Ok(false);
        }
        if self
            .state
            .read()
            .is_ok_and(|guard| guard.revoked_refs.contains(trimmed))
        {
            return Ok(false);
        }
        let Some((instance_id, key)) = parse_credential_ref(trimmed) else {
            return Ok(false);
        };
        let Some(binding) = self
            .secrets
            .connection_bindings()
            .get(instance_id)
            .map_err(map_keychain_failure)?
        else {
            return Ok(false);
        };
        if !binding_allows(Some(&binding), Some(normalized_route), key) {
            return Ok(false);
        }
        let status = self
            .secrets
            .list_keys(instance_id)
            .map_err(map_instance_secret_error)?;
        if !status.available || !status.keys.iter().any(|k| k == key) {
            return Ok(false);
        }
        self.bind_profile_revision(trimmed, profile_revision);
        Ok(true)
    }

    fn has_bound_credential(
        &self,
        credential_ref: &str,
        normalized_route: &str,
        profile_revision: u64,
    ) -> bool {
        let trimmed = credential_ref.trim();
        if normalized_route.trim().is_empty() {
            return false;
        }
        let Some((instance_id, key)) = parse_credential_ref(trimmed) else {
            return false;
        };
        if self.verify_state_locked(trimmed, profile_revision).is_err() {
            return false;
        }
        let Ok(Some(binding)) = self.secrets.connection_bindings().get(instance_id) else {
            return false;
        };
        if !binding_allows(Some(&binding), Some(normalized_route), key) {
            return false;
        }
        self.secrets
            .list_keys(instance_id)
            .is_ok_and(|status| status.available && status.keys.iter().any(|k| k == key))
    }

    fn invalidate_credential_binding(&self, credential_ref: &str) {
        self.invalidate_revision_binding(credential_ref);
    }

    fn revoke_credential(&self, credential_ref: &str) {
        self.revoke(credential_ref);
    }

    fn delete_credential(&self, credential_ref: &str) {
        let trimmed = credential_ref.trim();
        self.revoke(trimmed);
        if is_harness_managed_credential_ref(trimmed)
            && let Some((instance_id, key)) = parse_credential_ref(trimmed)
        {
            let _ = self.secrets.remove(instance_id, key);
            let _ = self.secrets.connection_bindings().clear(instance_id);
        }
    }
}

pub(super) fn resolve_local_trusted(
    plan: &AdmittedProviderPlan,
) -> Result<Option<RedactedSecret>, CredentialError> {
    if !is_loopback_route(&plan.normalized_route) {
        return Err(CredentialError::UnsupportedAuthMode);
    }
    Ok(None)
}

pub(super) fn required_credential_ref(
    plan: &AdmittedProviderPlan,
) -> Result<&str, CredentialError> {
    plan.credential_ref
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .ok_or(CredentialError::Missing)
}

pub(super) fn parse_credential_ref(credential_ref: &str) -> Option<(&str, &str)> {
    let (instance_id, key) = credential_ref.split_once('/')?;
    if instance_id.is_empty() || key.is_empty() || key.contains('/') {
        return None;
    }
    Some((instance_id, key))
}

fn map_keychain_failure(failure: Failure) -> CredentialError {
    match failure {
        Failure::Unusable => CredentialError::StoreUnavailable("keychain unavailable".into()),
        Failure::Blocked => CredentialError::Blocked("keychain blocked".into()),
        Failure::AccessDenied => {
            CredentialError::AccessDenied(KEYCHAIN_ACCESS_DENIED_MESSAGE.into())
        }
        Failure::Other => CredentialError::StoreUnavailable("keychain error".into()),
    }
}

fn map_instance_secret_error(error: InstanceSecretError) -> CredentialError {
    match error {
        InstanceSecretError::InvalidValue => CredentialError::InvalidSecret,
        InstanceSecretError::InvalidInstanceId
        | InstanceSecretError::InvalidKey
        | InstanceSecretError::RefusedKey
        | InstanceSecretError::TooManyKeys => CredentialError::BindingMismatch,
        InstanceSecretError::Unavailable => {
            CredentialError::StoreUnavailable("keychain unavailable".into())
        }
        InstanceSecretError::Blocked => CredentialError::Blocked("keychain blocked".into()),
        InstanceSecretError::KeychainAccessDenied => {
            CredentialError::AccessDenied(KEYCHAIN_ACCESS_DENIED_MESSAGE.into())
        }
        InstanceSecretError::Failed => CredentialError::StoreUnavailable("keychain error".into()),
    }
}
