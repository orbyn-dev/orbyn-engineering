//! Named Claude connections: their id, config dir, router environment and the connection's
//! own environment and bound keychain secrets for the CLI process.

use super::*;

impl ClaudeDriver {
    pub(super) fn instance_id(&self) -> &str {
        self.named.as_ref().map_or("claude", |(id, _)| id.as_str())
    }

    pub(super) fn instance_env(
        &self,
        confined: bool,
    ) -> Vec<(&'static str, zeroize::Zeroizing<String>)> {
        instance_env_for_spawn(
            self.instance_id(),
            self.config_dir.as_deref(),
            self.base_url.as_deref(),
            confined,
            None,
        )
    }

    /// This driver as a named connection, with the connection's environment and bound
    /// keychain secrets for its CLI process.
    pub(super) fn named(&self, instance: &ProviderInstance, env: InstanceEnv) -> Self {
        let keep_plain = |pairs: Vec<(String, String)>| -> Vec<(String, String)> {
            pairs
                .into_iter()
                .filter(|(key, _)| !crate::agents::engines::instances::is_endpoint_env_key(key))
                .collect()
        };
        Self {
            program: instance.program.clone().unwrap_or(self.program.clone()),
            named: Some((
                instance.id.clone(),
                instance.name.clone().unwrap_or(instance.id.clone()),
            )),
            auto_compact_window: instance
                .auto_compact_window
                .as_deref()
                .and_then(|window| window.parse().ok()),
            config_dir: instance.config_dir.clone(),
            base_url: instance.base_url.clone(),
            task_tools: self.task_tools,
            approval_timeout: self.approval_timeout,
            launch_env: keep_plain(env.plain),
            launch_secrets: keep_plain(env.secrets),
        }
    }

    /// The connection's spawn environment for a run: plain settings always, bound keychain
    /// secrets only while unconfined. Never logged.
    pub(super) fn instance_spawn_env(&self, confined: bool) -> Vec<(String, String)> {
        let mut env = self.launch_env.clone();
        if !confined {
            env.extend(self.launch_secrets.iter().cloned());
        }
        env
    }
}
