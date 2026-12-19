//! Launch environment for an ACP engine: the engine's own settings and a connection's plain
//! environment, with bound keychain secrets withheld whenever the run is confined.

use super::AcpDriver;

impl AcpDriver {
    pub(crate) fn with_launch_env(mut self, env: Vec<(String, String)>) -> Self {
        self.launch_env = env;
        self
    }

    /// The connection's bound keychain secrets; a confined run never receives them.
    pub(crate) fn with_launch_secrets(mut self, secrets: Vec<(String, String)>) -> Self {
        self.launch_secrets = secrets;
        self
    }

    pub(super) fn base_env(&self) -> Vec<(String, String)> {
        self.env_for(false)
    }

    /// The launch environment for a run: plain settings always (minus legacy secret-like keys
    /// when confined), bound secrets only while unconfined.
    pub(crate) fn env_for(&self, confined: bool) -> Vec<(String, String)> {
        let mut owned: Vec<(String, String)> = self
            .env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        if !self.launch_env.is_empty() {
            let plain: Vec<(String, String)> = if confined {
                self.launch_env
                    .iter()
                    .filter(|(k, _)| !crate::agents::engines::instances::is_secret_like_env_key(k))
                    .cloned()
                    .collect()
            } else {
                self.launch_env.clone()
            };
            crate::agents::agent_access::merge_env(&mut owned, plain);
        }
        if !confined && !self.launch_secrets.is_empty() {
            crate::agents::agent_access::merge_env(&mut owned, self.launch_secrets.clone());
        }
        owned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{CustomEngine, EngineTier};

    fn custom_acp() -> AcpDriver {
        AcpDriver::new(CustomEngine {
            id: "custom-acp".into(),
            name: "Custom ACP".into(),
            tier: EngineTier::Acp,
            target: "agent".into(),
            args: Vec::new(),
        })
        .with_launch_env(vec![
            ("PLAIN_SETTING".into(), "plain-value".into()),
            ("DEEPSEEK_API_KEY".into(), "sk-legacy-plain".into()),
        ])
        .with_launch_secrets(vec![
            ("ANTHROPIC_API_KEY".into(), "sk-bound".into()),
            ("ANTHROPIC_AUTH_TOKEN".into(), "token-bound".into()),
        ])
    }

    #[test]
    fn a_confined_custom_acp_run_withholds_every_bound_secret_and_keeps_plain_settings() {
        let driver = custom_acp();
        let confined = driver.env_for(true);
        assert!(
            confined
                .iter()
                .any(|(k, v)| k == "PLAIN_SETTING" && v == "plain-value"),
            "plain connection settings still reach the agent"
        );
        assert!(!confined.iter().any(|(k, _)| k == "DEEPSEEK_API_KEY"));
        assert!(!confined.iter().any(|(k, _)| k == "ANTHROPIC_API_KEY"));
        assert!(!confined.iter().any(|(k, _)| k == "ANTHROPIC_AUTH_TOKEN"));
        let unconfined = driver.env_for(false);
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "DEEPSEEK_API_KEY" && v == "sk-legacy-plain")
        );
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "ANTHROPIC_API_KEY" && v == "sk-bound")
        );
        assert!(
            unconfined
                .iter()
                .any(|(k, v)| k == "ANTHROPIC_AUTH_TOKEN" && v == "token-bound")
        );
    }
}
