//! Coordinate the private auth file with the committed profile in SQLite.
#[cfg(test)]
mod tests;

use orbyn_harness::{AuthMode, VerificationState};

use super::{
    CredentialStatus, HarnessConnectionError, HarnessConnectionsManager, ManagedProviderProfile,
    PersistedConnectionsState, canonical_harness_credential_ref, map_credential_error, revision,
};
use crate::agents::driver::harness::credentials::{
    CredentialError, RedactedSecret, validate_secret_value,
};

impl ManagedProviderProfile {
    pub(super) fn owns_key(&self) -> bool {
        self.credential_ref.is_some()
            && self.credential_ref == canonical_harness_credential_ref(&self.profile_id)
    }
}

impl HarnessConnectionsManager {
    // A file repaired after startup may now be readable but lack an in-memory
    // binding. Never reinstall the revision from a stale settings snapshot.
    pub(super) fn refresh_read_status(
        &self,
        profile: &mut ManagedProviderProfile,
    ) -> Result<(), HarnessConnectionError> {
        let retry = self.credentials.uses_local_store()
            && profile.owns_key()
            && profile.credential_status == CredentialStatus::Available;
        self.refresh_has_credential(profile);
        if retry && profile.credential_status == CredentialStatus::BindingMismatch {
            let _guard = self.lock_writes()?;
            let state = self.load_state()?;
            if let Some(current) = state.profiles.get(&profile.profile_id)
                && current.revision == profile.revision
                && !current.credential_revoked
                && current.verification != VerificationState::Restricted
                && let Some(slot) = current.credential_ref.as_deref()
                && current.owns_key()
            {
                let _ = self.credentials.bind_revision_if_route_matches(
                    slot,
                    &current.normalized_route,
                    current.revision,
                );
                self.refresh_has_credential(profile);
            }
        }
        Ok(())
    }

    fn cleanup_error(&self, error: CredentialError) -> HarnessConnectionError {
        if self.credentials.uses_local_store() {
            HarnessConnectionError::LocalCredentialCleanup
        } else {
            map_credential_error(error)
        }
    }

    pub(super) fn delete_key(&self, slot: &str) -> Result<(), HarnessConnectionError> {
        self.credentials
            .delete_checked(slot)
            .map_err(|e| self.cleanup_error(e))
    }

    pub(super) fn commit_secret(
        &self,
        state: &mut PersistedConnectionsState,
        profile: &mut ManagedProviderProfile,
        secret: &RedactedSecret,
    ) -> Result<(), HarnessConnectionError> {
        let slot = profile
            .credential_ref
            .as_deref()
            .filter(|_| profile.owns_key())
            .ok_or_else(|| {
                HarnessConnectionError::InvalidCredential("missing owned slot".into())
            })?;
        if self.credentials.uses_local_store() {
            // Burn the number before touching the file. A crash after staging
            // must never let a later edit or recreation adopt the abandoned key.
            let previous = state
                .profiles
                .get(&profile.profile_id)
                .map_or(0, |p| p.revision);
            profile.revision = revision::next(previous.max(self.retired_revision()?))?;
            self.retire_revision(profile.revision)?;
        }
        let revision = profile.revision;
        self.credentials
            .stage_secret(
                slot,
                &profile.normalized_route,
                revision,
                profile.auth_mode,
                secret,
            )
            .map_err(|e| match e {
                CredentialError::PublicationUncertain => {
                    HarnessConnectionError::LocalCredentialSync
                }
                _ if self.credentials.uses_local_store() => {
                    HarnessConnectionError::LocalCredentialStore
                }
                other => map_credential_error(other),
            })?;
        // Until Core switches to the file resolver, the saved key still
        // lives in Keychain. Preserve the explicit upgrade path on restart.
        if self.credentials.uses_local_store() {
            profile.credential_status = CredentialStatus::Available;
        } else {
            profile.credential_status = CredentialStatus::Legacy;
            profile.legacy_key_possible = true;
        }
        let previous = state
            .profiles
            .insert(profile.profile_id.clone(), profile.clone());
        let saved = self.save_state(state);
        let cleanup = self
            .credentials
            .finish_secret(slot, revision, saved.is_ok());
        if cleanup.is_err() && saved.is_err() {
            tracing::warn!("failed to discard an uncommitted local credential revision");
        }
        saved?;
        if let Err(error) = cleanup {
            // On a committed change the caller will return early. Retire the
            // former reference here too, even if cleanup could not be synced.
            if let Some(old) = previous.and_then(|p| p.credential_ref)
                && old != slot
            {
                self.credentials.invalidate_credential_binding(&old);
            }
            return Err(self.cleanup_error(error));
        }
        Ok(())
    }

    pub(super) fn replace_secret(
        &self,
        state: &mut PersistedConnectionsState,
        mut profile: ManagedProviderProfile,
        secret: RedactedSecret,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        if profile.auth_mode == AuthMode::NoneLocalTrusted {
            return Err(HarnessConnectionError::InvalidCredential(
                "local no-key profile does not accept an API key".into(),
            ));
        }
        let canonical = canonical_harness_credential_ref(&profile.profile_id).ok_or_else(|| {
            HarnessConnectionError::InvalidCredential(
                "profile_id must use letters, digits, '-', '_', or '.' (max 64 chars) to store an API key"
                    .into(),
            )
        })?;
        let old = profile.credential_ref.replace(canonical);
        profile.credential_revoked = false;
        profile.invalidate_probe();
        profile.clear_detected_models();
        self.commit_secret(state, &mut profile, &secret)?;
        if let Some(old) = old
            && profile.credential_ref.as_ref() != Some(&old)
        {
            self.credentials.invalidate_credential_binding(&old);
        }
        self.refresh_has_credential(&mut profile);
        Ok(profile)
    }

    pub fn import_legacy_secret(
        &self,
        id: &str,
        expected_revision: u64,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        let (profile, slot) = legacy_profile(&state, id, expected_revision)?;
        if !profile.owns_key()
            || profile.credential_revoked
            || profile.verification == VerificationState::Restricted
            || profile.auth_mode == AuthMode::NoneLocalTrusted
            || profile.credential_status != CredentialStatus::Legacy
            || self.credentials.credential_status(
                &slot,
                &profile.normalized_route,
                profile.revision,
                profile.auth_mode,
            ) != CredentialStatus::Missing
        {
            return Err(HarnessConnectionError::InvalidCredential(
                "enter a new key for this destination".into(),
            ));
        }
        let secret = self
            .credentials
            .legacy_secret(&slot, &profile.normalized_route)
            .map_err(map_credential_error)?;
        validate_secret_value(secret.expose()).map_err(map_credential_error)?;
        self.replace_secret(&mut state, profile, secret)
    }

    pub fn remove_legacy_secret(
        &self,
        id: &str,
        expected_revision: u64,
    ) -> Result<ManagedProviderProfile, HarnessConnectionError> {
        let _guard = self.lock_writes()?;
        let mut state = self.load_state()?;
        let (mut profile, slot) = legacy_profile(&state, id, expected_revision)?;
        self.refresh_has_credential(&mut profile);
        if !self.credentials.uses_local_store() || !profile.owns_key() || !profile.has_credential {
            return Err(HarnessConnectionError::InvalidCredential(
                "save a working local API key before removing the keychain copy".into(),
            ));
        }
        self.credentials
            .remove_legacy(&slot)
            .map_err(map_credential_error)?;
        profile.legacy_key_possible = false;
        state
            .profiles
            .insert(profile.profile_id.clone(), profile.clone());
        self.save_state(&state)?;
        self.refresh_has_credential(&mut profile);
        Ok(profile)
    }
}

fn legacy_profile(
    state: &PersistedConnectionsState,
    id: &str,
    expected_revision: u64,
) -> Result<(ManagedProviderProfile, String), HarnessConnectionError> {
    let profile = state
        .profiles
        .get(id.trim())
        .ok_or_else(|| HarnessConnectionError::NotFound(id.to_owned()))?;
    if profile.revision != expected_revision {
        return Err(HarnessConnectionError::EndpointChangedRebindRequired {
            profile_id: profile.profile_id.clone(),
            session_revision: expected_revision,
            current_revision: profile.revision,
        });
    }
    let slot = canonical_harness_credential_ref(&profile.profile_id)
        .filter(|_| profile.profile_id == id.trim() && profile.legacy_key_possible)
        .ok_or_else(|| HarnessConnectionError::InvalidCredential("no legacy key".into()))?;
    Ok((profile.clone(), slot))
}
