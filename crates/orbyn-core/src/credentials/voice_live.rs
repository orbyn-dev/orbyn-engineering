//! Keychain-only API key storage for optional cloud Live Talker providers
//! (`gemini_live`, `openai_realtime`).
//!
//! Keys are stored exclusively in the OS keychain under the dedicated `"voice-live:<provider>"`
//! namespace, never persisted in SQLite or `VoiceConfig`, never logged, and never echoed by
//! any HTTP route.

use zeroize::Zeroizing;

use super::{CredentialError, Credentials, MAX_KEY_LEN};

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
        let account = voice_live_account(provider)?;
        match self.backend.get(&self.service, &account) {
            Ok(Some(bytes)) => Ok(!bytes.is_empty()),
            Ok(None) => Ok(false),
            Err(failure) => Err(Self::map(failure)),
        }
    }

    /// Saves or replaces a Live Talker API key in the OS keychain for `provider`.
    pub fn voice_live_key_save(&self, provider: &str, key: &str) -> Result<(), CredentialError> {
        let account = voice_live_account(provider)?;
        let key = key.trim();
        if key.is_empty()
            || key.len() > MAX_KEY_LEN
            || key.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(CredentialError::InvalidKey);
        }
        self.backend
            .set(&self.service, &account, key.as_bytes())
            .map_err(Self::map)
    }

    /// Deletes a saved Live Talker API key from the OS keychain.
    pub fn voice_live_key_remove(&self, provider: &str) -> Result<(), CredentialError> {
        let account = voice_live_account(provider)?;
        self.backend
            .delete(&self.service, &account)
            .map_err(Self::map)
    }

    /// Reads the zeroizing Live Talker API key strictly for outbound WebSocket auth headers.
    pub fn voice_live_key_secret(
        &self,
        provider: &str,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        let account = voice_live_account(provider)?;
        match self
            .backend
            .get(&self.service, &account)
            .map_err(Self::map)?
        {
            Some(bytes) if !bytes.is_empty() => String::from_utf8(bytes.to_vec())
                .map(|value| Some(Zeroizing::new(value)))
                .map_err(|_| CredentialError::Failed),
            _ => Ok(None),
        }
    }
}
