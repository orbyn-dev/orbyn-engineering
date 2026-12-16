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
    /// login/logout, MCP OAuth and `login status`): the same plain environment, bound keychain
    /// secrets and declared `server_url` as its runs, so those reads use the selected account
    /// and endpoint. Empty for the base engine or another provider's id; never logged.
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
        let mut env = self.instance_launch_env(&instance).all();
        if let Some(url) = crate::agents::providers::instance_store::declared_endpoint(&instance) {
            env.push(("OPENAI_BASE_URL".to_owned(), url));
        }
        env
    }
}
