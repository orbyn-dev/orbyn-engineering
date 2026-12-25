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
            control_ask: self.control_ask.clone(),
        }
    }

    /// The connection's spawn environment for a run: plain settings always (excluding
    /// secret-like legacy keys on confined runs), bound keychain secrets only while
    /// unconfined. Never logged.
    pub(super) fn instance_spawn_env(&self, confined: bool) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = if confined {
            self.launch_env
                .iter()
                .filter(|(key, _)| !crate::agents::engines::instances::is_secret_like_env_key(key))
                .cloned()
                .collect()
        } else {
            self.launch_env.clone()
        };
        if !confined {
            env.extend(self.launch_secrets.iter().cloned());
        }
        env
    }

    /// Builds the spawn environment pairs for a run, injecting `CLAUDE_CODE_ENABLE_CFC=1`
    /// when unconfined and Chrome integration is enabled.
    pub(super) fn build_launch_env(
        &self,
        spec: &RunSpec,
        chrome_enabled: bool,
    ) -> crate::error::Result<Vec<(String, String)>> {
        let confined = spec.confine.is_some();
        let env = run_env(
            self.task_tools,
            confined,
            std::env::var_os("CLAUDE_CODE_ENABLE_TODO_TOOLS").as_deref(),
        );
        let identity = spec.crew_task.as_deref().map_or_else(Vec::new, |task| {
            worker_env(task, "claude", spec.model.as_deref())
        });
        let agent = crate::agents::agent_access::env(spec);
        let forge = crate::agents::driver::forge_env::prepare_run_forge_env(
            &spec.run_dir,
            spec.forge_identity.as_ref(),
        )?;
        let extra = self.instance_env(confined);
        let mut out: Vec<(String, String)> = with_identity(&env, &identity)
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        if !confined && chrome_enabled {
            out.push(("CLAUDE_CODE_ENABLE_CFC".into(), "1".into()));
        }
        out.extend(agent);
        out.extend(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.as_str().to_owned())),
        );
        // The connection's own environment (for example an explicit instance ANTHROPIC_API_KEY)
        // comes last; confined workers keep plain settings and withhold every bound secret.
        out.extend(self.instance_spawn_env(confined));
        if spec.forge_identity.is_some() {
            out.retain(|(k, _)| {
                !crate::source_control::forge::auth_context::AMBIENT_GITHUB_ENV_VARS
                    .iter()
                    .any(|s| k.eq_ignore_ascii_case(s))
            });
            out.extend(forge);
        }
        Ok(out)
    }

    /// The environment for auxiliary CLI processes (MCP App calls, MCP OAuth and
    /// session forks): the connection's own environment and bound secrets, never
    /// logged. These runs are unconfined.
    pub(super) fn control_env(&self) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = self
            .instance_env(false)
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.as_str().to_owned()))
            .collect();
        env.extend(self.launch_env.iter().cloned());
        env.extend(self.launch_secrets.iter().cloned());
        env
    }
}
