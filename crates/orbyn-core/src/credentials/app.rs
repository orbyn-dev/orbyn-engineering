//! The core's side of the engine API-key setting: the per-engine opt-in lives in the local settings
//! table (`engine_credentials.<engine>`, never synced, default off); the key lives only in the keychain
//! through [`Credentials`]. The routes and a driver's spawn call these and nothing else.

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{EngineCredentialsState, EngineCredentialsStatus};

#[cfg(any(test, feature = "test-support"))]
use super::VaultKeyProvider;
#[cfg(debug_assertions)]
use super::backend::{DebugMemory, Failure};
use super::{
    CredentialError, Credentials, ENGINES, EnvSets, InstanceSecretError, InstanceSecretStatus,
    InstanceSecrets, MemoryVaultKeyProvider, SecretBackend, SpawnSecret, Status, VaultService,
};
#[cfg(any(not(test), feature = "test-support"))]
use super::{KeychainOrFileKeyProvider, default_vault_service};
use crate::app::Core;
use crate::store::Store;

fn setting_key(engine: &str) -> String {
    format!("engine_credentials.{engine}")
}

/// Reads an allowlisted engine's keychain secret when its opt-in setting is enabled.
/// Shared by [`Core::engine_spawn_secret`] and `EngineManager` so both enforce the exact same
/// opt-in and keychain-only policy.
pub(crate) fn engine_spawn_secret_from(
    store: &crate::store::Store,
    credentials: &Credentials,
    engine: &str,
) -> Result<Option<SpawnSecret>, CredentialError> {
    if !ENGINES.iter().any(|e| e.engine == engine) {
        return Err(CredentialError::UnknownEngine);
    }
    let opted_in = match store.setting(&setting_key(engine)) {
        Ok(value) => value.as_deref() == Some("1"),
        Err(error) => {
            tracing::error!(%error, "engine credentials opt-in could not be read");
            return Err(CredentialError::Failed);
        }
    };
    credentials.take_for_spawn(engine, opted_in)
}

/// The in-process backend a debug build's keychain stores open, or `None` for the system keychain.
/// `memory` is `ORBYN_E2E_MEMORY_CREDENTIALS`, a store that works and keeps tracker tokens off the
/// keychain; `unavailable` is `ORBYN_E2E_KEYCHAIN_UNAVAILABLE`, a store that answers every call the way
/// a machine with no keychain does. Both are read in debug builds only.
#[cfg(debug_assertions)]
fn debug_backend(memory: bool, unavailable: bool) -> Option<DebugMemory> {
    if !memory && !unavailable {
        return None;
    }
    let backend = DebugMemory::default();
    if unavailable {
        // No keychain at all (-25291 and the other codes `failure_of` maps here): the answer a platform
        // with no keychain gives, which the library reads as a `planned` set and a value write refuses
        // as 503 `keychain_unavailable` (crates/orbyn-core/src/library/mod.rs, `keychain_error`).
        backend.fail_with(Some(Failure::Unusable));
    }
    Some(backend)
}

impl Core {
    /// Replaces the keychain store, for tests: they use memory and never the real keychain.
    #[cfg(feature = "test-support")]
    pub fn with_credentials(mut self, credentials: Credentials) -> Self {
        self.engines.set_credentials(credentials.clone());
        let instance_secrets = InstanceSecrets::new(
            credentials.backend().clone(),
            super::default_instance_env_service(),
        );
        self.engines.set_instance_secrets(instance_secrets.clone());
        let harness_credentials: Arc<
            dyn crate::agents::driver::harness::HarnessCredentialResolver,
        > = Arc::new(
            crate::agents::driver::harness::InstanceSecretHarnessResolver::new(instance_secrets),
        );
        let harness_connections = Arc::new(
            crate::agents::driver::harness::HarnessConnectionsManager::new(
                self.store.clone(),
                Arc::clone(&harness_credentials),
            ),
        );
        let _ = harness_connections.hydrate_bound_credentials();
        self.engines
            .set_harness_connections(harness_connections.clone(), harness_credentials);
        self.harness_connections = harness_connections;
        self.antigravity.set_credentials(credentials.clone());
        self.org_billing_credentials = credentials.clone();
        self.vault = Arc::new(Self::keychain_vault(
            self.store.clone(),
            &self.config.data_dir,
            credentials.backend().clone(),
        ));
        let _ = self.vault.sync_redaction_needles();
        self.credentials = credentials;
        self
    }

    #[cfg(any(not(test), feature = "test-support"))]
    fn keychain_vault(
        store: Arc<Store>,
        dir: &Path,
        backend: Arc<dyn SecretBackend>,
    ) -> VaultService {
        VaultService::new(
            store,
            Arc::new(KeychainOrFileKeyProvider::new(
                backend,
                default_vault_service(),
                dir.join(".vault-master.key"),
            )),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_vault_key_provider(mut self, provider: Arc<dyn VaultKeyProvider>) -> Self {
        self.vault = Arc::new(VaultService::new(self.store.clone(), provider));
        let _ = self.vault.sync_redaction_needles();
        self
    }

    pub(crate) fn build_vault_service(
        store: Arc<Store>,
        dir: &Path,
        backend: Arc<dyn SecretBackend>,
    ) -> VaultService {
        #[cfg(test)]
        {
            let _ = (dir, backend);
            VaultService::new(store, Arc::new(MemoryVaultKeyProvider::new()))
        }
        #[cfg(not(test))]
        {
            #[cfg(debug_assertions)]
            if std::env::var("ORBYN_E2E_MEMORY_CREDENTIALS").as_deref() == Ok("1") {
                return VaultService::new(store, Arc::new(MemoryVaultKeyProvider::new()));
            }
            let _ = MemoryVaultKeyProvider::new;
            Self::keychain_vault(store, dir, backend)
        }
    }

    /// Replaces the environment-set keychain, for tests: they use memory and never the real keychain.
    #[cfg(feature = "test-support")]
    pub fn with_env_sets(mut self, env_sets: super::EnvSets) -> Self {
        self.env_sets = env_sets;
        self
    }

    /// The store a normal build opens: the macOS keychain, or nothing where there is none.
    pub(crate) fn system_credentials() -> Credentials {
        Credentials::system(super::default_service())
    }

    /// The tracker-token store: a debug build started with `ORBYN_E2E_MEMORY_CREDENTIALS=1` keeps its
    /// tokens in this process instead of the keychain, for a real-service run against a stand-in, and one
    /// started with `ORBYN_E2E_KEYCHAIN_UNAVAILABLE=1` gets a keychain that answers every call the way a
    /// machine with no usable keychain does. A release build reads neither variable and always opens the
    /// system store.
    #[cfg(debug_assertions)]
    pub(crate) fn issue_credentials() -> Credentials {
        Self::issue_credentials_with(
            std::env::var("ORBYN_E2E_MEMORY_CREDENTIALS").as_deref() == Ok("1"),
            std::env::var("ORBYN_E2E_KEYCHAIN_UNAVAILABLE").as_deref() == Ok("1"),
        )
    }

    /// The choice [`Self::issue_credentials`] makes, without the environment, so tests can prove each.
    #[cfg(debug_assertions)]
    pub(crate) fn issue_credentials_with(memory: bool, unavailable: bool) -> Credentials {
        match debug_backend(memory, unavailable) {
            Some(backend) => {
                Credentials::new(std::sync::Arc::new(backend), super::default_service())
            }
            None => Credentials::system(super::default_service()),
        }
    }

    /// A release build's tracker-token store: the system keychain, always; the debug memory and
    /// no-keychain switches do not exist here.
    #[cfg(not(debug_assertions))]
    pub(crate) fn issue_credentials() -> Credentials {
        Self::system_credentials()
    }

    /// The personal-library environment-set store: the macOS keychain, or nothing where there is none. A
    /// debug build started with `ORBYN_E2E_KEYCHAIN_UNAVAILABLE=1` gets this process answering as that
    /// "nothing" does, so a real-service run can show the Planned state on a machine with a keychain; a
    /// release build never reads the variable.
    #[cfg(debug_assertions)]
    pub(crate) fn issue_env_sets() -> EnvSets {
        Self::issue_env_sets_with(
            std::env::var("ORBYN_E2E_KEYCHAIN_UNAVAILABLE").as_deref() == Ok("1"),
        )
    }

    /// The choice [`Self::issue_env_sets`] makes, without the environment, so tests can prove each.
    #[cfg(debug_assertions)]
    pub(crate) fn issue_env_sets_with(unavailable: bool) -> EnvSets {
        match debug_backend(false, unavailable) {
            Some(backend) => {
                EnvSets::new(std::sync::Arc::new(backend), super::default_env_service())
            }
            None => EnvSets::system(super::default_env_service()),
        }
    }

    /// A release build's environment-set store: the system keychain, always.
    #[cfg(not(debug_assertions))]
    pub(crate) fn issue_env_sets() -> EnvSets {
        EnvSets::system(super::default_env_service())
    }

    fn credentials_opt_in(&self, engine: &str) -> Result<bool, CredentialError> {
        if !ENGINES.iter().any(|e| e.engine == engine) {
            return Err(CredentialError::UnknownEngine);
        }
        match self.store.setting(&setting_key(engine)) {
            Ok(value) => Ok(value.as_deref() == Some("1")),
            Err(error) => {
                tracing::error!(%error, "engine credentials opt-in could not be read");
                Err(CredentialError::Failed)
            }
        }
    }

    /// What the person may be told: the engine, the opt-in and whether a key is saved. Never the key.
    pub fn engine_credentials_status(
        &self,
        engine: &str,
    ) -> Result<EngineCredentialsStatus, CredentialError> {
        let opted_in = self.credentials_opt_in(engine)?;
        let state = match self.credentials.status(engine, opted_in)? {
            Status::Off => EngineCredentialsState::Off,
            Status::Unavailable => EngineCredentialsState::Unavailable,
            Status::Blocked => EngineCredentialsState::Blocked,
            Status::NotSaved => EngineCredentialsState::NotSaved,
            Status::Saved => EngineCredentialsState::Saved,
        };
        Ok(EngineCredentialsStatus {
            engine: engine.to_owned(),
            opted_in,
            present: state == EngineCredentialsState::Saved,
            state,
        })
    }

    /// Turns the opt-in on or off. Off keeps any saved item (status then reads off); remove deletes it.
    pub fn set_engine_credentials_opt_in(
        &self,
        engine: &str,
        opted_in: bool,
    ) -> Result<EngineCredentialsStatus, CredentialError> {
        self.credentials_opt_in(engine)?;
        if let Err(error) = self
            .store
            .set_setting(&setting_key(engine), if opted_in { "1" } else { "0" })
        {
            tracing::error!(%error, "engine credentials opt-in could not be saved");
            return Err(CredentialError::Failed);
        }
        crate::agents::engines::start_issue::clear_signed_out_start_issue(engine);
        self.engines.invalidate_statuses_sync();
        self.invalidate_readiness(engine);
        self.engine_credentials_status(engine)
    }

    /// Saves or replaces the key in the keychain, only while the opt-in is on.
    pub fn save_engine_credentials_key(
        &self,
        engine: &str,
        key: &str,
    ) -> Result<EngineCredentialsStatus, CredentialError> {
        let opted_in = self.credentials_opt_in(engine)?;
        self.credentials.save(engine, opted_in, key)?;
        crate::agents::engines::start_issue::clear_signed_out_start_issue(engine);
        self.engines.invalidate_statuses_sync();
        self.invalidate_readiness(engine);
        self.engine_credentials_status(engine)
    }

    /// Deletes the saved key. Works with the opt-in off, so turning it off can always be followed by a clean-up.
    ///
    /// Revoking also stops that engine's running threads through the ordinary cancel path, after the item is
    /// gone, and answers how many runs were stopped. A failed removal stops nothing and says so.
    pub fn remove_engine_credentials_key(
        &self,
        engine: &str,
    ) -> Result<(EngineCredentialsStatus, usize), CredentialError> {
        self.credentials_opt_in(engine)?;
        self.credentials.remove(engine)?;
        crate::agents::engines::start_issue::clear_signed_out_start_issue(engine);
        self.engines.invalidate_statuses_sync();
        self.invalidate_readiness(engine);
        let stopped = self.stop_engine_runs(engine);
        Ok((self.engine_credentials_status(engine)?, stopped))
    }

    /// Cancels every run that has not ended on an engine of this family, by the same path as the Stop
    /// button, and counts the cancellations that were accepted. A run already over is not counted.
    pub(crate) fn stop_engine_runs(&self, family: &str) -> usize {
        let runs = match self.store.active_run_engines() {
            Ok(runs) => runs,
            Err(error) => {
                tracing::error!(%error, "could not list the runs to stop");
                return 0;
            }
        };
        let mut stopped = 0;
        for (run_id, engine) in runs {
            let run_family = self
                .engines
                .driver(&engine)
                .map_or_else(|_| engine.clone(), |driver| driver.family());
            if run_family == family && self.runs.cancel(&run_id).is_ok() {
                stopped += 1;
            }
        }
        stopped
    }

    /// The key for a child's environment, honouring the opt-in setting: `None` when it is off or nothing
    /// is saved. A driver calls this at spawn and puts [`SpawnSecret::expose`] in `SpawnSecret::env` of the
    /// child, and nowhere else. The engine host's pools reach it through `agents::driver::host::secrets_from`,
    /// so a host's spawn environment gets a key from here and from no other place.
    pub fn engine_spawn_secret(
        &self,
        engine: &str,
    ) -> Result<Option<SpawnSecret>, CredentialError> {
        engine_spawn_secret_from(&self.store, &self.credentials, engine)
    }

    fn instance_secrets_store(&self) -> InstanceSecrets {
        InstanceSecrets::new(
            self.credentials.backend().clone(),
            super::default_instance_env_service(),
        )
    }

    /// Returns `{ available, keys }` for a provider instance's secret env vars. Never values.
    pub fn instance_secret_keys(
        &self,
        instance_id: &str,
    ) -> Result<InstanceSecretStatus, InstanceSecretError> {
        if !crate::agents::engines::instances::valid_instance_id(instance_id) {
            return Err(InstanceSecretError::InvalidInstanceId);
        }
        self.instance_secrets_store().list_keys(instance_id)
    }

    /// Saves or replaces a write-only secret env var for `instance_id` in the OS keychain.
    pub fn save_instance_secret(
        &self,
        instance_id: &str,
        key: &str,
        value: &str,
    ) -> Result<InstanceSecretStatus, InstanceSecretError> {
        if !crate::agents::engines::instances::valid_instance_id(instance_id) {
            return Err(InstanceSecretError::InvalidInstanceId);
        }
        self.instance_secrets_store().save(instance_id, key, value)
    }

    /// Removes a secret env var for `instance_id` from the OS keychain.
    pub fn remove_instance_secret(
        &self,
        instance_id: &str,
        key: &str,
    ) -> Result<InstanceSecretStatus, InstanceSecretError> {
        if !crate::agents::engines::instances::valid_instance_id(instance_id) {
            return Err(InstanceSecretError::InvalidInstanceId);
        }
        self.instance_secrets_store().remove(instance_id, key)
    }

    /// Returns all saved `(env_key, SpawnSecret)` pairs for spawning `instance_id`.
    /// Each `SpawnSecret` zeroizes on drop and hides its value in `Debug`.
    pub fn take_instance_secrets_for_spawn(&self, instance_id: &str) -> Vec<(String, SpawnSecret)> {
        self.instance_secrets_store().take_for_spawn(instance_id)
    }

    /// Whether a Claude router auth token is saved in the keychain for `instance_id`.
    pub fn claude_router_token_saved(&self, instance_id: &str) -> Result<bool, CredentialError> {
        self.credentials.claude_router_token_saved(instance_id)
    }

    /// Saves or replaces a Claude router auth token in the keychain for `instance_id`.
    pub fn claude_router_token_save(
        &self,
        instance_id: &str,
        token: &str,
    ) -> Result<(), CredentialError> {
        self.credentials
            .claude_router_token_save(instance_id, token)
    }

    /// Removes the saved Claude router auth token for `instance_id`.
    pub fn claude_router_token_remove(&self, instance_id: &str) -> Result<(), CredentialError> {
        self.credentials.claude_router_token_remove(instance_id)
    }

    /// Reads the Claude router auth token for child spawn (`ANTHROPIC_AUTH_TOKEN`) only when
    /// its persisted endpoint binding matches `endpoint`.
    pub fn claude_router_token_for_spawn_bound(
        &self,
        instance_id: &str,
        endpoint: Option<&str>,
    ) -> Result<Option<SpawnSecret>, CredentialError> {
        self.credentials
            .claude_router_token_for_spawn_bound(instance_id, endpoint)
    }

    pub fn vault(&self) -> &VaultService {
        &self.vault
    }
}
