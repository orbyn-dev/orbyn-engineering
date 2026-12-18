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
        let Ok(instances) = self.instances() else {
            return Vec::new();
        };
        let Some(instance) = instances
            .into_iter()
            .find(|instance| instance.id == engine_id && instance.driver == "codex")
        else {
            return Vec::new();
        };
        self.instance_launch_env(&instance).all()
    }

    /// The bundled DeepSeek runtime as this manager can launch it. The manager's
    /// cache folder sits inside the data folder, so its parent is Orbyn's data folder.
    pub(super) fn deepseek_bundled(&self) -> crate::agents::deepseek::runtime::Bundled {
        let data_dir = self
            .config
            .cache_dir
            .as_deref()
            .and_then(std::path::Path::parent);
        crate::agents::deepseek::runtime::resolve(self.config.deepseek_runtime.as_deref(), data_dir)
            .unwrap_or_else(|| crate::agents::deepseek::runtime::Bundled::Unavailable {
                problem: "This Orbyn build does not include the DeepSeek runtime. Install a release build of Orbyn to use DeepSeek.".to_owned(),
            })
    }

    /// Applies Orbyn's bundled DeepSeek launch and built-in keychain secret (when `engine.id == "deepseek"`),
    /// preserving any user/instance env while keeping `DSH_HOME` / `DSH_AGENTS_HOME` authoritative.
    pub(super) fn apply_deepseek_bundled(
        &self,
        engine: &mut orbyn_contracts::CustomEngine,
        launch_env: &mut Vec<(String, String)>,
        extra_secrets: &mut Vec<(String, String)>,
        creds: &crate::credentials::Credentials,
    ) -> crate::agents::deepseek::runtime::Bundled {
        let state = self.deepseek_bundled();
        if let crate::agents::deepseek::runtime::Bundled::Ready(launch) = &state {
            let mut bundled_engine = crate::agents::deepseek::runtime::engine(launch);
            bundled_engine.id.clone_from(&engine.id);
            bundled_engine.name.clone_from(&engine.name);
            *engine = bundled_engine;
            let not_dsh_path = |(k, _): &(String, String)| {
                !k.eq_ignore_ascii_case("DSH_HOME") && !k.eq_ignore_ascii_case("DSH_AGENTS_HOME")
            };
            launch_env.retain(not_dsh_path);
            extra_secrets.retain(not_dsh_path);
            crate::agents::agent_access::merge_env(launch_env, launch.env.clone());
        }
        if engine.id == "deepseek"
            && let Ok(Some(secret)) =
                crate::credentials::engine_spawn_secret_from(&self.store, creds, "deepseek")
        {
            crate::agents::agent_access::merge_env(
                extra_secrets,
                vec![(secret.env.to_owned(), secret.expose().to_owned())],
            );
        }
        state
    }
}
