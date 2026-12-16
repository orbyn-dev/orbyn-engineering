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

    /// The launch environment for a run: plain settings always, bound secrets only while
    /// unconfined.
    pub(super) fn env_for(&self, confined: bool) -> Vec<(String, String)> {
        let mut owned: Vec<(String, String)> = self
            .env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        if !self.launch_env.is_empty() {
            crate::agents::agent_access::merge_env(&mut owned, self.launch_env.clone());
        }
        if !confined && !self.launch_secrets.is_empty() {
            crate::agents::agent_access::merge_env(&mut owned, self.launch_secrets.clone());
        }
        owned
    }

}
