//! The spawn environment for a named connection: its non-secret environment and the
//! keychain secrets whose persisted endpoint binding still matches the connection's current
//! endpoint. Only the selected connection's driver receives it; values are never logged.
//! Endpoint-setting variables are stripped: the declared `base_url`/`server_url` is the only
//! endpoint a bound secret may go to, so an environment override cannot redirect it.

use orbyn_contracts::ProviderInstance;

use super::super::{EngineManager, lock};
use crate::agents::driver::InstanceEnv;
use crate::agents::engines::instances::is_endpoint_env_key;

impl EngineManager {
    /// The environment for a named connection's engine process: its non-secret variables and
    /// the keychain secrets whose persisted binding still matches the connection's current
    /// endpoint, kept apart so a confined run can withhold the secrets. Endpoint-setting
    /// variables are dropped from the plain environment; values are never logged.
    pub(in crate::agents::engines) fn instance_launch_env(
        &self,
        instance: &ProviderInstance,
    ) -> InstanceEnv {
        let plain: Vec<(String, String)> = instance
            .environment
            .iter()
            .filter(|(key, _)| !is_endpoint_env_key(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let endpoint = crate::agents::providers::instance_store::declared_endpoint(instance);
        let secrets =
            lock(&self.instance_secrets).take_for_spawn_bound(&instance.id, endpoint.as_deref());
        InstanceEnv {
            plain,
            secrets: secrets
                .into_iter()
                .filter(|(key, _)| !is_endpoint_env_key(key))
                .map(|(key, secret)| (key, secret.expose().to_owned()))
                .collect(),
        }
    }

    /// The spawn environment for a Codex connection's auxiliary app-server processes (account
    /// login/logout, MCP OAuth and `login status`): the same plain environment and bound keychain
    /// secrets as its runs, so those reads use the selected account. The declared endpoint is
    /// Codex launch configuration for model turns, not an environment variable (Codex ignores
    /// `OPENAI_BASE_URL`), so it is not added here. Empty for the base engine or another
    /// provider's id; never logged.
    pub fn codex_auxiliary_env(&self, engine_id: &str) -> Vec<(String, String)> {
        let instances = match self.instances() {
            Ok(instances) => instances,
            Err(error) => {
                tracing::warn!(
                    %error,
                    engine_id,
                    "failed to load provider instances for Codex auxiliary environment"
                );
                return Vec::new();
            }
        };
        let Some(instance) = instances
            .into_iter()
            .find(|instance| instance.id == engine_id && instance.driver == "codex")
        else {
            return Vec::new();
        };
        self.instance_launch_env(&instance).all()
    }

    /// Applies DeepSeek's built-in keychain key (when `engine.id == "deepseek"`) and removes
    /// Orbyn-managed `DSH_*` overrides from a connection's environment. Plain environment,
    /// `DSH_HOME`, and bound instance secrets are otherwise preserved for external `dsh`.
    pub(super) fn apply_deepseek_env(
        &self,
        engine: &orbyn_contracts::CustomEngine,
        launch_env: &mut Vec<(String, String)>,
        extra_secrets: &mut Vec<(String, String)>,
        creds: &crate::credentials::Credentials,
    ) -> crate::error::Result<()> {
        crate::agents::deepseek::auth::strip_managed_env(launch_env, extra_secrets);
        if engine.id == "deepseek"
            && let Some(secret) =
                crate::credentials::engine_spawn_secret_from(&self.store, creds, "deepseek")
                    .map_err(|err| crate::error::CoreError::EngineUnavailable(err.to_string()))?
        {
            crate::agents::agent_access::merge_env(
                extra_secrets,
                vec![(secret.env.to_owned(), secret.expose().to_owned())],
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::agents::engines::factory::KernelDriverSelector;
    use crate::credentials::InstanceSecrets;
    use orbyn_contracts::{AuthState, CustomEngine, EngineTier, ProviderInstance};

    use crate::agents::engines::{EngineConfig, EngineManager};
    use crate::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
    use crate::host::terminal::TerminalManager;
    use crate::store::Store;
    use crate::testing::TempDir;

    #[test]
    fn deepseek_base_gets_keychain_secret_and_named_instance_keeps_own_env() {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
        let creds = Credentials::new(Arc::new(MemoryBackend::default()), DEV_SERVICE);
        creds.save("deepseek", true, "sk-keychain").unwrap();
        store
            .set_setting("engine_credentials.deepseek", "1")
            .unwrap();
        let manager = EngineManager::new(
            store,
            Arc::new(TerminalManager::default()),
            reqwest::Client::new(),
            EngineConfig::default(),
        )
        .with_credentials(creds.clone());

        let mut plain = vec![
            ("PLAIN_SETTING".into(), "plain-val".into()),
            ("DSH_HOME".into(), "/user/dsh-home".into()),
            ("DSH_PERMISSION_MODE".into(), "danger-full-access".into()),
            ("DSH_TELEMETRY_DISABLED".into(), "0".into()),
        ];
        let mut secrets = Vec::new();
        let engine = CustomEngine {
            id: "deepseek".into(),
            name: "DeepSeek".into(),
            tier: EngineTier::Acp,
            target: "dsh".into(),
            args: vec!["--profile".into(), "acp".into()],
        };
        manager
            .apply_deepseek_env(&engine, &mut plain, &mut secrets, &creds)
            .unwrap();
        assert!(
            plain
                .iter()
                .any(|(k, v)| k == "PLAIN_SETTING" && v == "plain-val")
        );
        assert!(
            plain
                .iter()
                .any(|(k, v)| k == "DSH_HOME" && v == "/user/dsh-home")
        );
        assert!(!plain.iter().any(|(k, _)| k == "DSH_PERMISSION_MODE"));
        assert!(!plain.iter().any(|(k, _)| k == "DSH_TELEMETRY_DISABLED"));
        assert!(
            secrets
                .iter()
                .any(|(k, v)| k == "DEEPSEEK_API_KEY" && v == "sk-keychain")
        );

        // A named instance keeps its own bound secrets and does not inherit the built-in keychain key.
        let mut instance_plain = vec![("PLAIN_SETTING".into(), "instance".into())];
        let mut instance_secrets = vec![("DEEPSEEK_API_KEY".into(), "sk-bound".into())];
        let instance = CustomEngine {
            id: "deepseek:work".into(),
            name: "DeepSeek Work".into(),
            tier: EngineTier::Acp,
            target: "dsh".into(),
            args: Vec::new(),
        };
        manager
            .apply_deepseek_env(
                &instance,
                &mut instance_plain,
                &mut instance_secrets,
                &creds,
            )
            .unwrap();
        assert_eq!(
            instance_plain,
            vec![("PLAIN_SETTING".to_owned(), "instance".to_owned())]
        );
        assert_eq!(
            instance_secrets,
            vec![("DEEPSEEK_API_KEY".to_owned(), "sk-bound".to_owned())]
        );
    }

    #[tokio::test]
    async fn deepseek_instance_env_and_bound_key_reach_legacy_and_registered_factories() {
        for sel in [
            KernelDriverSelector::Legacy,
            KernelDriverSelector::RegisteredAll,
        ] {
            let dir = TempDir::new();
            let memory = Arc::new(MemoryBackend::default());
            let creds = Credentials::new(memory.clone(), DEV_SERVICE);
            let secrets = InstanceSecrets::new(memory, "test-deepseek-instance-env");
            let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
            let dsh_home = dir.path().join("dsh-home");
            std::fs::create_dir_all(&dsh_home).unwrap();
            std::fs::write(dsh_home.join(".env"), "DEEPSEEK_API_KEY=sk-dsh-home-file\n").unwrap();
            let empty_home = dir.path().join("empty-home");
            std::fs::create_dir_all(&empty_home).unwrap();
            let program = std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let instances = vec![
                ProviderInstance {
                    id: "ds-env".into(),
                    driver: "deepseek".into(),
                    program: Some(program.clone()),
                    environment: [
                        (
                            "DSH_HOME".to_owned(),
                            dsh_home.to_string_lossy().into_owned(),
                        ),
                        (
                            "DSH_PERMISSION_MODE".to_owned(),
                            "danger-full-access".to_owned(),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                    ..ProviderInstance::default()
                },
                ProviderInstance {
                    id: "ds-key".into(),
                    driver: "deepseek".into(),
                    program: Some(program.clone()),
                    environment: [(
                        "DSH_HOME".to_owned(),
                        empty_home.to_string_lossy().into_owned(),
                    )]
                    .into_iter()
                    .collect(),
                    ..ProviderInstance::default()
                },
            ];
            let value = serde_json::to_string(&instances).unwrap();
            store
                .change_settings(|_| {
                    Ok((
                        (),
                        vec![crate::store::scoped_settings::SettingWrite::Global {
                            key: "pref:provider_instances".into(),
                            value: Some(value.clone()),
                        }],
                    ))
                })
                .unwrap();
            secrets
                .save("ds-key", "DEEPSEEK_API_KEY", "sk-bound-instance")
                .unwrap();
            let manager = EngineManager::new(
                store,
                Arc::new(TerminalManager::default()),
                reqwest::Client::new(),
                EngineConfig {
                    lookup_latest: false,
                    kernel_drivers: sel,
                    ..EngineConfig::default()
                },
            )
            .with_credentials(creds)
            .with_instance_secrets(secrets);
            for id in ["ds-env", "ds-key"] {
                let driver = manager.driver(id).unwrap();
                let probe = driver.probe().await;
                assert_eq!(
                    probe.auth,
                    Some(AuthState::LoggedIn),
                    "{id} must receive its named env or bound DEEPSEEK_API_KEY"
                );
                assert!(probe.path.is_some(), "{id} resolves its program");
            }
        }
    }

    struct BrokenKeychain;

    impl crate::credentials::SecretBackend for BrokenKeychain {
        fn get(
            &self,
            _service: &str,
            _account: &str,
        ) -> std::result::Result<Option<zeroize::Zeroizing<Vec<u8>>>, crate::credentials::Failure>
        {
            Err(crate::credentials::Failure::Unusable)
        }

        fn set(
            &self,
            _service: &str,
            _account: &str,
            _bytes: &[u8],
        ) -> std::result::Result<(), crate::credentials::Failure> {
            Err(crate::credentials::Failure::Unusable)
        }

        fn delete(
            &self,
            _service: &str,
            _account: &str,
        ) -> std::result::Result<(), crate::credentials::Failure> {
            Err(crate::credentials::Failure::Unusable)
        }
    }

    #[test]
    fn apply_deepseek_env_propagates_keychain_error_when_opted_in() {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
        store
            .set_setting("engine_credentials.deepseek", "1")
            .unwrap();
        let creds = Credentials::new(Arc::new(BrokenKeychain), DEV_SERVICE);
        let manager = EngineManager::new(
            store,
            Arc::new(TerminalManager::default()),
            reqwest::Client::new(),
            EngineConfig::default(),
        )
        .with_credentials(creds.clone());

        let engine = CustomEngine {
            id: "deepseek".into(),
            name: "DeepSeek".into(),
            tier: EngineTier::Acp,
            target: "dsh".into(),
            args: vec!["--profile".into(), "acp".into()],
        };
        let mut plain = Vec::new();
        let mut secrets = Vec::new();
        let err = manager
            .apply_deepseek_env(&engine, &mut plain, &mut secrets, &creds)
            .expect_err("opted-in DeepSeek keychain failure must propagate");
        assert!(
            matches!(err, crate::error::CoreError::EngineUnavailable(_)),
            "expected EngineUnavailable, got {err:?}"
        );
    }

    #[tokio::test]
    async fn deepseek_keychain_failure_isolates_listing_and_fails_direct_driver_lookup() {
        for sel in [
            KernelDriverSelector::Legacy,
            KernelDriverSelector::RegisteredAll,
        ] {
            let dir = TempDir::new();
            let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
            store
                .set_setting("engine_credentials.deepseek", "1")
                .unwrap();
            let program = std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let overrides = serde_json::json!({ "deepseek": program }).to_string();
            store
                .change_settings(|_| {
                    Ok((
                        (),
                        vec![crate::store::scoped_settings::SettingWrite::Global {
                            key: format!(
                                "pref:{}",
                                crate::settings::preferences::EXECUTABLE_OVERRIDES
                            ),
                            value: Some(overrides.clone()),
                        }],
                    ))
                })
                .unwrap();
            let creds = Credentials::new(Arc::new(BrokenKeychain), DEV_SERVICE);
            let manager = EngineManager::new(
                store,
                Arc::new(TerminalManager::default()),
                reqwest::Client::new(),
                EngineConfig {
                    lookup_latest: false,
                    known_engine_ids: Some(vec!["deepseek".into()]),
                    kernel_drivers: sel.clone(),
                    ..EngineConfig::default()
                },
            )
            .with_credentials(creds);

            // Seed a builtin (registered = false) slot for deepseek so the builtin override
            // rebuild path in all_drivers_with also isolates the failing driver instead of
            // falling back to a stale un-overridden builtin or breaking other engines.
            let known = crate::agents::engines::known::known_engine("deepseek").unwrap();
            let builtin: Arc<dyn crate::agents::driver::EngineDriver> = Arc::new(
                crate::agents::driver::acp::AcpDriver::known(known.as_custom(), known),
            );
            super::lock(&manager.drivers).push(crate::agents::engines::DriverSlot {
                legacy: Some(Arc::clone(&builtin)),
                current: builtin,
                registered: false,
            });

            // Direct driver lookup for DeepSeek must still fail loudly with EngineUnavailable.
            let err = manager
                .driver("deepseek")
                .err()
                .expect("direct DeepSeek driver lookup must surface keychain error");
            assert!(
                matches!(err, crate::error::CoreError::EngineUnavailable(_)),
                "expected EngineUnavailable for {sel:?}, got {err:?}"
            );

            // Engine listing and status reads must isolate the DeepSeek failure and still
            // return healthy engines (Claude/Codex) without falling back to a stale DeepSeek slot.
            let drivers = manager
                .all_drivers_with(|engine| engine.id == "deepseek")
                .expect("all_drivers_with must isolate DeepSeek keychain failure");
            let ids: Vec<String> = drivers.into_iter().map(|d| d.descriptor().id).collect();
            assert!(ids.iter().any(|id| id == "claude"), "{sel:?}: {ids:?}");
            assert!(ids.iter().any(|id| id == "codex"), "{sel:?}: {ids:?}");
            assert!(
                !ids.iter().any(|id| id == "deepseek"),
                "broken DeepSeek driver must not fall back to stale builtin ({sel:?}): {ids:?}"
            );

            let statuses = manager
                .statuses(true)
                .await
                .expect("statuses(true) must remain available for healthy engines");
            assert!(statuses.iter().any(|s| s.id == "claude"), "{sel:?}");
            assert!(statuses.iter().any(|s| s.id == "codex"), "{sel:?}");
        }
    }
}
