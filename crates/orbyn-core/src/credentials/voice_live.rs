//! Keychain-only API key storage for optional cloud Live Talker providers
//! (`gemini_live`, `openai_realtime`).
//!
//! Keys are stored exclusively in the OS keychain under the dedicated `"voice-live:<provider>"`
//! namespace, never persisted in SQLite or `VoiceConfig`, never logged, and never echoed by
//! any HTTP route.

use zeroize::Zeroizing;

use super::{CredentialError, Credentials};

/// Supported cloud Live Talker providers that accept an OS-keychain API key.
pub const VOICE_LIVE_PROVIDERS: &[&str] = &["gemini_live", "openai_realtime"];

fn voice_live_account(provider: &str) -> Result<String, CredentialError> {
    if VOICE_LIVE_PROVIDERS.contains(&provider) {
        Ok(format!("voice-live:{provider}"))
    } else {
        Err(CredentialError::UnknownEngine)
    }
}

impl Credentials {
    /// Returns whether a Live Talker API key is saved in the OS keychain for `provider`.
    /// Never returns the key value, length, or any prefix/suffix.
    pub fn voice_live_key_saved(&self, provider: &str) -> Result<bool, CredentialError> {
        self.account_saved(&voice_live_account(provider)?)
    }

    /// Saves or replaces a Live Talker API key in the OS keychain for `provider`.
    pub fn voice_live_key_save(&self, provider: &str, key: &str) -> Result<(), CredentialError> {
        self.account_save(&voice_live_account(provider)?, key)
    }

    /// Deletes a saved Live Talker API key from the OS keychain.
    pub fn voice_live_key_remove(&self, provider: &str) -> Result<(), CredentialError> {
        self.account_remove(&voice_live_account(provider)?)
    }

    /// Reads the zeroizing Live Talker API key strictly for outbound WebSocket auth headers.
    pub fn voice_live_key_secret(
        &self,
        provider: &str,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        self.account_secret(&voice_live_account(provider)?)
    }
}
