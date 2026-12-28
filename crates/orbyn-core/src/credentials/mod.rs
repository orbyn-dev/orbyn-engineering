//! Per-engine API keys in the OS keychain, by the person's opt-in. Until now Orbyn never read, stored
//! or forwarded an engine's token (docs/architecture.md). This module is the one exception, and it is
//! narrow:
//!
//! - **Opt-in per engine.** Nothing is read or written unless the caller says the person turned the
//!   setting on for that engine (`enabled`), and only for the engines in [`ENGINES`].
//! - **Keychain only.** One generic-password item per engine in the OS keychain. There is no file, no
//!   database row and no fallback store: with no usable keychain, [`Status::Unavailable`] and nothing
//!   is saved.
//! - **Never shown again.** The key is write-only to the person. The only way out is
//!   [`Credentials::take_for_spawn`], which a driver calls to put the key in a child's environment
//!   (for example `CURSOR_API_KEY`), never in a frame, a log, an error or a route's answer.
//! - **Revocable.** [`Credentials::remove`] deletes the item.
//!
//! No value is ever formatted: [`SpawnSecret`] prints nothing in `Debug`, zeroizes on drop, and the
//! errors carry no key text. The web page and the routes get [`Status`] only.
//!
//! A second keychain use, approved by the owner, sits beside it: [`EnvSets`] keeps the **values of personal-library environment
//! sets** (docs/execution-profiles-and-library.md, Part 2) under its own service name (`app.orbyn.engineering.env-sets`, with a
//! `.dev` twin), one item per key, account `<set id>/<KEY>`. It follows the same rules (keychain only, write-only, no value in any
//! format or answer) and is a separate namespace: the [`ENGINES`] allowlist is untouched, no engine-key call can read a set and no
//! set call can read an engine key. A set's values reach one place only, the environment of a workflow run the person starts, and
//! never an engine spawn.

mod app;
mod backend;
mod bindings;
mod env_sets;
mod instance_secrets;
mod vault;
#[cfg(test)]
mod vault_tests;
mod voice_live;

pub use voice_live::VOICE_LIVE_PROVIDERS;

pub(crate) use app::engine_spawn_secret_from;

#[cfg(test)]
mod acl_tests;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use zeroize::Zeroizing;

#[cfg(any(test, feature = "test-support"))]
pub use backend::MemoryBackend;
#[cfg(all(
    target_os = "macos",
    any(feature = "engine-client", feature = "engine-credentials")
))]
pub use backend::SystemKeychain;
pub use backend::{Failure, SecretBackend};
pub use bindings::{
    BindingRecord, CONNECTION_BINDING_DEV_SERVICE, CONNECTION_BINDING_RELEASE_SERVICE,
    ConnectionBindings, ROUTER_TOKEN_ALIAS, allows as binding_allows,
    default_connection_binding_service, endpoint_matches, host_of, normalize_endpoint,
};
pub use env_sets::{
    ENV_DEV_SERVICE, ENV_RELEASE_SERVICE, EnvError, EnvSecret, EnvSets, KeyProblem, MAX_KEY_NAME,
    MAX_VALUE_BYTES, check_key_name, default_env_service,
};
pub use instance_secrets::{
    HARNESS_SECRET_INSTANCE_PREFIX, INSTANCE_ENV_DEV_SERVICE, INSTANCE_ENV_RELEASE_SERVICE,
    InstanceSecretError, InstanceSecretStatus, InstanceSecrets, MAX_INSTANCE_SECRETS,
    default_instance_env_service, valid_harness_profile_id,
};
pub use vault::{
    KeychainOrFileKeyProvider, MemoryVaultKeyProvider, VaultKeyProvider, VaultService,
    default_vault_service,
};

/// The keychain service name of a development or unsigned build; a signed release uses its own, so
/// neither reads the other's items (the same rule as the account device, docs/account.md).
pub const DEV_SERVICE: &str = "app.orbyn.engineering.engine-keys.dev";

/// The keychain service name of a release build (`debug_assertions` off).
pub const RELEASE_SERVICE: &str = "app.orbyn.engineering.engine-keys";

/// The service this build uses: [`DEV_SERVICE`] with debug assertions, [`RELEASE_SERVICE`] without.
/// The build has no signed-or-not flag, so this follows the account device's dev/release split
/// (`debug_assertions`); an unsigned optimized build therefore uses the release name.
pub const fn default_service() -> &'static str {
    if cfg!(debug_assertions) {
        DEV_SERVICE
    } else {
        RELEASE_SERVICE
    }
}

/// The longest key we accept. Real keys are far shorter; the bound keeps a paste of a file out.
pub const MAX_KEY_LEN: usize = 512;

/// An engine that may keep a key, and the environment variable its host reads at spawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineKey {
    pub engine: &'static str,
    pub env: &'static str,
}

/// The allowlist. Adding an engine is a code change and a security-review item, never a setting.
pub const ENGINES: &[EngineKey] = &[
    EngineKey {
        engine: "cursor",
        env: "CURSOR_API_KEY",
    },
    EngineKey {
        engine: "antigravity-gemini",
        env: "GEMINI_API_KEY",
    },
    EngineKey {
        engine: "antigravity-vertex",
        env: "GOOGLE_API_KEY",
    },
    EngineKey {
        engine: "deepseek",
        env: "DEEPSEEK_API_KEY",
    },
];

/// The issue trackers that read with a keychain token (docs/issues.md). GitHub reads through the person's own
/// `gh` and keeps nothing. Adding one is a code change and a security-review item, never a setting.
pub const TRACKERS: &[&str] = &["gitlab", "azure_devops", "forgejo", "linear"];

fn tracker_account(tracker: &str) -> Result<String, CredentialError> {
    if TRACKERS.contains(&tracker) {
        Ok(format!("tracker:{tracker}"))
    } else {
        Err(CredentialError::UnknownEngine)
    }
}

fn claude_router_account(instance_id: &str) -> Result<String, CredentialError> {
    let mut chars = instance_id.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && instance_id.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        Ok(format!("claude-router:{instance_id}"))
    } else {
        Err(CredentialError::UnknownEngine)
    }
}

/// What the person may be told. Never the key, not even its length or last characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The opt-in is off for this engine.
    Off,
    /// No usable keychain on this platform or session; nothing can be saved.
    Unavailable,
    /// The keychain exists and refused for now (locked, denied, prompt cancelled).
    Blocked,
    /// Opted in and no key is saved.
    NotSaved,
    /// A key is saved in the keychain.
    Saved,
}

/// User-facing message returned when the login keychain is unlocked but macOS refused this
/// build ACL access to a saved item. Never contains any secret material.
pub const KEYCHAIN_ACCESS_DENIED_MESSAGE: &str = "macOS refused this build access to the saved keychain item; re-enter and save the key, or allow Orbyn in Keychain Access.";

/// Why a call failed. No variant carries key text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CredentialError {
    #[error("this engine does not keep a key")]
    UnknownEngine,
    #[error("keeping a key for this engine is off")]
    Off,
    #[error("the key is empty, too long or has a space or line break")]
    InvalidKey,
    #[error("there is no usable keychain here")]
    Unavailable,
    #[error("the keychain refused for now")]
    Blocked,
    #[error("{}", KEYCHAIN_ACCESS_DENIED_MESSAGE)]
    AccessDenied,
    #[error("the keychain failed")]
    Failed,
}

/// A key on its way into a child's environment. It prints nothing and zeroizes when dropped.
pub struct SpawnSecret {
    pub env: &'static str,
    value: Zeroizing<String>,
}

impl SpawnSecret {
    pub(crate) fn from_value(env: &'static str, value: String) -> Self {
        Self {
            env,
            value: Zeroizing::new(value),
        }
    }

    /// The value, for `Command::env` only.
    pub fn expose(&self) -> &str {
        &self.value
    }
}

impl std::fmt::Debug for SpawnSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpawnSecret")
            .field("env", &self.env)
            .finish_non_exhaustive()
    }
}

/// The keychain-backed store. `service` is [`DEV_SERVICE`] in an unsigned build.
#[derive(Clone)]
pub struct Credentials {
    backend: Arc<dyn SecretBackend>,
    service: String,
}

impl Credentials {
    pub fn new(backend: Arc<dyn SecretBackend>, service: impl Into<String>) -> Self {
        Self {
            backend,
            service: service.into(),
        }
    }

    /// The macOS login keychain; on other platforms there is no backend, so every call says unavailable.
    pub fn system(service: impl Into<String>) -> Self {
        Self::new(backend::system(), service)
    }

    /// The underlying keychain backend, shared with sibling services under separate service names.
    pub(crate) fn backend(&self) -> &Arc<dyn SecretBackend> {
        &self.backend
    }

    fn entry(engine: &str) -> Result<&'static EngineKey, CredentialError> {
        ENGINES
            .iter()
            .find(|e| e.engine == engine)
            .ok_or(CredentialError::UnknownEngine)
    }

    fn map(failure: Failure) -> CredentialError {
        match failure {
            Failure::Unusable => CredentialError::Unavailable,
            Failure::Blocked => CredentialError::Blocked,
            Failure::AccessDenied => CredentialError::AccessDenied,
            Failure::Other => CredentialError::Failed,
        }
    }

    /// The state the person sees. `enabled` is the engine's opt-in setting.
    pub fn status(&self, engine: &str, enabled: bool) -> Result<Status, CredentialError> {
        let entry = Self::entry(engine)?;
        if !enabled {
            return Ok(Status::Off);
        }
        match self.backend.get(&self.service, entry.engine) {
            Ok(Some(bytes)) if !bytes.is_empty() => Ok(Status::Saved),
            Ok(_) => Ok(Status::NotSaved),
            Err(Failure::Unusable) => Ok(Status::Unavailable),
            Err(Failure::Blocked | Failure::AccessDenied) => Ok(Status::Blocked),
            Err(Failure::Other) => Err(CredentialError::Failed),
        }
    }

    /// Saves or replaces the key. The caller drops its copy of `key` right after.
    pub fn save(&self, engine: &str, enabled: bool, key: &str) -> Result<(), CredentialError> {
        let entry = Self::entry(engine)?;
        if !enabled {
            return Err(CredentialError::Off);
        }
        let key = key.trim();
        if key.is_empty()
            || key.len() > MAX_KEY_LEN
            || key.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(CredentialError::InvalidKey);
        }
        self.backend
            .set(&self.service, entry.engine, key.as_bytes())
            .map_err(Self::map)
    }

    /// Revokes: deletes the item. Works with the opt-in off too, so turning it off can always clean up.
    pub fn remove(&self, engine: &str) -> Result<(), CredentialError> {
        let entry = Self::entry(engine)?;
        self.backend
            .delete(&self.service, entry.engine)
            .map_err(Self::map)
    }

    /// The key for a child's environment, or `None` when the opt-in is off or nothing is saved.
    /// This is the only way a key leaves the keychain.
    pub fn take_for_spawn(
        &self,
        engine: &str,
        enabled: bool,
    ) -> Result<Option<SpawnSecret>, CredentialError> {
        let entry = Self::entry(engine)?;
        if !enabled {
            return Ok(None);
        }
        match self
            .backend
            .get(&self.service, entry.engine)
            .map_err(Self::map)?
        {
            Some(bytes) if !bytes.is_empty() => {
                let value =
                    String::from_utf8(bytes.to_vec()).map_err(|_| CredentialError::Failed)?;
                Ok(Some(SpawnSecret {
                    env: entry.env,
                    value: Zeroizing::new(value),
                }))
            }
            _ => Ok(None),
        }
    }
}

impl Credentials {
    pub(super) fn account_saved(&self, account: &str) -> Result<bool, CredentialError> {
        match self.backend.get(&self.service, account) {
            Ok(Some(bytes)) => Ok(!bytes.is_empty()),
            Ok(None) => Ok(false),
            Err(failure) => Err(Self::map(failure)),
        }
    }

    pub(super) fn account_save(&self, account: &str, value: &str) -> Result<(), CredentialError> {
        let value = value.trim();
        if value.is_empty()
            || value.len() > MAX_KEY_LEN
            || value.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(CredentialError::InvalidKey);
        }
        self.backend
            .set(&self.service, account, value.as_bytes())
            .map_err(Self::map)
    }

    pub(super) fn account_remove(&self, account: &str) -> Result<(), CredentialError> {
        self.backend
            .delete(&self.service, account)
            .map_err(Self::map)
    }

    pub(super) fn account_secret(
        &self,
        account: &str,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        match self
            .backend
            .get(&self.service, account)
            .map_err(Self::map)?
        {
            Some(bytes) if !bytes.is_empty() => String::from_utf8(bytes.to_vec())
                .map(|value| Some(Zeroizing::new(value)))
                .map_err(|_| CredentialError::Failed),
            _ => Ok(None),
        }
    }

    /// Whether a tracker token is saved. Never the token.
    pub fn tracker_saved(&self, tracker: &str) -> Result<bool, CredentialError> {
        self.account_saved(&tracker_account(tracker)?)
    }

    /// Saves or replaces a tracker token. The caller drops its copy right after.
    pub fn tracker_save(&self, tracker: &str, token: &str) -> Result<(), CredentialError> {
        self.account_save(&tracker_account(tracker)?, token)
    }

    /// Deletes the token. Fine when there is none.
    pub fn tracker_remove(&self, tracker: &str) -> Result<(), CredentialError> {
        self.account_remove(&tracker_account(tracker)?)
    }

    /// The token for a request to the tracker's own host, and nowhere else.
    pub fn tracker_token(
        &self,
        tracker: &str,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        self.account_secret(&tracker_account(tracker)?)
    }
}

impl Credentials {
    /// Endpoint bindings for saved per-instance credentials, in their own keychain service.
    pub fn connection_bindings(&self) -> ConnectionBindings {
        ConnectionBindings::new(self.backend.clone(), default_connection_binding_service())
    }

    /// Whether a Claude router auth token is saved for this instance. Never the token.
    pub fn claude_router_token_saved(&self, instance_id: &str) -> Result<bool, CredentialError> {
        self.account_saved(&claude_router_account(instance_id)?)
    }

    /// Saves or replaces a Claude router auth token for this instance.
    pub fn claude_router_token_save(
        &self,
        instance_id: &str,
        token: &str,
    ) -> Result<(), CredentialError> {
        self.account_save(&claude_router_account(instance_id)?, token)
    }

    /// Deletes the saved Claude router auth token. Fine when there is none.
    pub fn claude_router_token_remove(&self, instance_id: &str) -> Result<(), CredentialError> {
        self.account_remove(&claude_router_account(instance_id)?)
    }

    /// The Claude router auth token for a child's `ANTHROPIC_AUTH_TOKEN` environment variable,
    /// released only while the persisted binding matches `endpoint` and names the token.
    pub fn claude_router_token_for_spawn_bound(
        &self,
        instance_id: &str,
        endpoint: Option<&str>,
    ) -> Result<Option<SpawnSecret>, CredentialError> {
        let account = claude_router_account(instance_id)?;
        let binding = self
            .connection_bindings()
            .get(instance_id)
            .map_err(Self::map)?;
        if !binding_allows(binding.as_ref(), endpoint, ROUTER_TOKEN_ALIAS) {
            return Ok(None);
        }
        match self
            .backend
            .get(&self.service, &account)
            .map_err(Self::map)?
        {
            Some(bytes) if !bytes.is_empty() => {
                let value =
                    String::from_utf8(bytes.to_vec()).map_err(|_| CredentialError::Failed)?;
                Ok(Some(SpawnSecret {
                    env: "ANTHROPIC_AUTH_TOKEN",
                    value: Zeroizing::new(value),
                }))
            }
            _ => Ok(None),
        }
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}
