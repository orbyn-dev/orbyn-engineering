//! The spawn environment for a named connection: its non-secret environment and the
//! keychain secrets whose persisted endpoint binding still matches the connection's current
//! endpoint. Only the selected connection's driver receives it; values are never logged.

use orbyn_contracts::ProviderInstance;

use super::super::{EngineManager, lock};

impl EngineManager {
    /// The environment for a named connection's engine process: its non-secret variables and
    /// the keychain secrets whose persisted binding still matches the connection's current
    /// endpoint. Only the selected connection's driver receives it; values are never logged.
    pub(in crate::agents::engines) fn instance_launch_env(
        &self,
        instance: &ProviderInstance,
    ) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = instance
            .environment
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let endpoint = crate::agents::providers::instance_store::declared_endpoint(instance);
        let secrets =
            lock(&self.instance_secrets).take_for_spawn_bound(&instance.id, endpoint.as_deref());
        for (key, secret) in secrets {
            env.push((key, secret.expose().to_owned()));
        }
        env
    }
}
