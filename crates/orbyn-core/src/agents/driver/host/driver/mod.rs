use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::agents::context_recovery::{CompactionRoute, OpenCodeHandshake, host_route};
use crate::agents::driver::host::acp::{self, HostAcpAgent};
use crate::agents::driver::host::connection::RequestError;
use crate::agents::driver::host::frames::ErrorKind;
use crate::agents::driver::host::pool::{HostStatus, Pool};
use crate::agents::driver::pipes::resolve_engine;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineProbe, InstanceEnv, ModelCatalog, ProbeDir, RunKind,
    RunSpec,
};
use crate::error::{CoreError, Result};

mod catalog;
mod claude;
mod engine_driver;
pub(crate) use crate::agents::deepseek::compaction;
pub(in crate::agents::driver::host) use catalog::refused;
use catalog::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EnginePath {
    #[default]
    Sdk,
    Cli,
}

impl EnginePath {
    /// The `claude_engine_path` setting's value.
    pub fn from_preference(value: &Value) -> Result<Self> {
        match value.as_str() {
            Some("sdk") => Ok(Self::Sdk),
            Some("cli") => Ok(Self::Cli),
            _ => Err(CoreError::Invalid(
                "claude_engine_path is sdk or cli.".into(),
            )),
        }
    }
}

/// Read at the start of every run, so a change applies to the next run with no restart. An error
/// fails the run: an unreadable choice never becomes the other path.
pub type PathSetting = Arc<dyn Fn() -> Result<EnginePath> + Send + Sync>;

/// The SDK path always: families whose person has no choice.
pub(super) fn always_sdk() -> PathSetting {
    Arc::new(|| Ok(EnginePath::Sdk))
}

/// Non-secret check for whether a credential is saved in the OS keychain.
pub type SavedKeyCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// Lookup for a Claude instance's router auth token (`ANTHROPIC_AUTH_TOKEN`) at spawn time.
pub type RouterTokenLookup =
    Arc<dyn Fn(&str, Option<&str>) -> Option<crate::credentials::SpawnSecret> + Send + Sync>;

pub struct HostDriver {
    pub(super) inner: Arc<dyn EngineDriver>,
    pub(in crate::agents::driver::host) pool: Arc<Pool>,
    /// The person's own program (`claude`), which the SDK drives.
    pub(in crate::agents::driver::host) program: String,
    /// The launch arguments the person configured for `program`; only Pi sends them.
    pub(super) args: Vec<String>,
    /// The ACP agent this driver starts; `None` for every other family.
    pub(super) acp: Option<HostAcpAgent>,
    pub(super) path: PathSetting,
    pub(super) has_saved_key: Option<SavedKeyCheck>,
    pub(super) cursor_auth_dir: Option<PathBuf>,
    /// Person's opt-in to Claude's modern task tools (`ORBYN_CLAUDE_TASK_TOOLS=1`).
    pub(super) claude_task_tools: bool,
    /// Last OpenCode `open` reply's compaction facts; read-only, declared by the handshake.
    opencode_handshake: Arc<std::sync::Mutex<Option<OpenCodeHandshake>>>,

    /// Optional token threshold before Claude auto-compacts.
    pub(super) auto_compact_window: Option<u32>,
    /// Named instance id, when this driver serves a `ProviderInstance`.
    pub(super) instance_id: Option<String>,
    /// Optional explicit `CLAUDE_CONFIG_DIR` for a Claude instance.
    pub(super) claude_config_dir: Option<String>,
    /// Optional explicit `ANTHROPIC_BASE_URL` for a Claude instance.
    pub(super) claude_base_url: Option<String>,
    /// Optional keychain lookup for `ANTHROPIC_AUTH_TOKEN` when `claude_base_url` is set.
    pub(super) claude_router_token: Option<RouterTokenLookup>,
    /// The named connection's non-secret environment and bound keychain secrets (split so
    /// confined runs withhold secrets): Claude `sdk.env`, OpenCode `serverPassword`.
    pub(super) instance_env: InstanceEnv,
    /// Tests read the Claude history from a fixture root instead of the person's folder.
    #[cfg(test)]
    pub(super) history_root: Option<PathBuf>,
}

impl HostDriver {
    fn has_cursor_browser_auth(&self) -> bool {
        let instance_id = self.instance_id.as_deref();
        if let Some(dir) = &self.cursor_auth_dir {
            return crate::agents::driver::host::cursor::has_saved_browser_auth(dir, instance_id);
        }
        std::env::var_os("ORBYN_CURSOR_AUTH_DIR")
            .filter(|dir| !dir.is_empty())
            .is_some_and(|dir| {
                crate::agents::driver::host::cursor::has_saved_browser_auth(
                    std::path::Path::new(&dir),
                    instance_id,
                )
            })
    }

    pub(super) fn cursor_instance_state_dir(&self) -> Option<PathBuf> {
        let instance_id = self.instance_id.as_deref()?;
        self.cursor_auth_dir.as_deref().and_then(|base| {
            crate::agents::driver::host::cursor::instance_state_dir(base, Some(instance_id))
        })
    }

    pub(super) fn cursor_open_options(&self, spec: &RunSpec) -> Value {
        if let Some(instance_id) = self.instance_id.as_deref() {
            let state_dir = self.cursor_instance_state_dir();
            crate::agents::driver::host::cursor::open_options(
                spec,
                Some(instance_id),
                state_dir.as_deref(),
                &self.instance_env,
            )
        } else {
            crate::agents::driver::host::options::cursor(spec, &self.instance_env)
        }
    }

    pub(super) async fn cursor_revert_session(
        &self,
        cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        let state_dir = self.cursor_instance_state_dir();
        crate::agents::driver::host::cursor::revert_session(
            &self.pool,
            cwd,
            session,
            before_turn,
            self.instance_id.as_deref(),
            state_dir.as_deref(),
        )
        .await
    }

    pub(super) async fn cursor_one_shot(
        &self,
        prompt: &str,
        model: Option<&str>,
        cwd: Option<&Path>,
    ) -> Result<String> {
        let state_dir = self.cursor_instance_state_dir();
        crate::agents::driver::host::cursor::one_shot(
            &self.pool,
            prompt,
            model,
            cwd,
            self.instance_id.as_deref(),
            state_dir.as_deref(),
        )
        .await
    }

    pub(super) fn has_cursor_key(&self) -> bool {
        has_cursor_login_env()
            || self.has_saved_key.as_ref().is_some_and(|check| check())
            || self.has_cursor_browser_auth()
    }

    /// Cursor's `models` RPC through the engine host: requires a saved or env API key and
    /// never falls back to `cursor-agent` or notes a start failure.
    pub(super) async fn cursor_models(&self) -> Result<Option<ModelCatalog>> {
        if !self.has_cursor_key() {
            return Err(CoreError::EngineUnavailable(
                "API key required. Save a Cursor API key under API key storage to load models."
                    .to_owned(),
            ));
        }
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        match connection.request("models", json!({})).await {
            Ok(reply) => Ok(Some(cursor_catalog(&reply))),
            Err(RequestError::Unsupported(_)) => Ok(None),
            Err(error) => {
                if self.pool.is_sdk_missing() || error.sdk_missing() {
                    return Err(CoreError::EngineUnavailable(
                        "This build does not include the Cursor SDK.".to_owned(),
                    ));
                }
                if let RequestError::Failed(host_error) = &error
                    && host_error.effective_kind() == ErrorKind::Auth
                {
                    return Err(CoreError::EngineUnavailable(
                        "API key required. Check your saved Cursor API key and try again."
                            .to_owned(),
                    ));
                }
                Err(refused(error))
            }
        }
    }

    /// Pi's host-wide `models`: the host starts a throwaway `pi` in a private folder with the person's program and
    /// launch arguments and lists what it reports. A failed request is the caller's error; only a host that does
    /// not offer the request leaves Pi without a catalog.
    pub(super) async fn pi_models(&self) -> Result<Option<ModelCatalog>> {
        let connection = self
            .pool
            .acquire()
            .await
            .map_err(|unavailable| CoreError::EngineUnavailable(unavailable.0))?;
        let probe = ProbeDir::new()?;
        let mut fields = json!({ "cwd": probe.path(), "piPath": self.program });
        if !self.args.is_empty() {
            fields["args"] = json!(self.args);
        }
        match connection.request("models", fields).await {
            Ok(reply) => Ok(Some(acp::catalog(&reply))),
            Err(RequestError::Unsupported(_)) => Ok(None),
            Err(error) => Err(refused(error)),
        }
    }

    /// The host family's capabilities around the wrapped driver's descriptor.
    pub(super) fn host_descriptor(&self) -> EngineDescriptor {
        let mut descriptor = self.inner.descriptor();
        // The Cursor SDK has no approval request: the one mode is No approvals, whatever the Rust driver offered.
        if self.pool.family == "cursor" {
            descriptor.capabilities.permission_modes =
                vec![orbyn_contracts::PermissionMode::NoApprovals];
        }
        // When configured for the CLI path, the wrapped Rust driver runs and owns its capabilities.
        let cli_path = (self.path)().is_ok_and(|path| path == EnginePath::Cli);
        if !cli_path {
            apply_host_family_capabilities(&self.pool.family, &mut descriptor.capabilities);
        }
        // Pi reaches Orbyn's MCP tools (skill tools included) through Orbyn's own extension (`pi_extension`).
        descriptor
    }

    /// Remember the read-only OpenCode handshake facts that choose its compaction owner.
    pub(super) fn note_opencode_handshake(&self, family: &str, opened: &Value) {
        if family != "opencode" {
            return;
        }
        // Refresh on every open, including a reply without the flag: an old owner must not lag a
        // newer run's handshake; an undetermined reply leaves the route undecided again.
        *self
            .opencode_handshake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            OpenCodeHandshake::from_open_reply(opened);
    }

    /// The route this host family declares; only OpenCode carries handshake facts.
    pub(super) fn host_compaction_route(&self) -> CompactionRoute {
        match self.pool.family.as_str() {
            "opencode" => {
                let handshake = self
                    .opencode_handshake
                    .lock()
                    .ok()
                    .and_then(|guard| guard.clone());
                host_route("opencode", handshake.as_ref())
            }
            "pi" | "cursor" | "muse" | "claude" | "codex" => host_route(&self.pool.family, None),
            _ => self.inner.compaction_route(),
        }
    }

    /// True for the Claude family while the person's setting is the CLI path: the wrapped Rust driver runs, so it may warm.
    pub(super) fn warms(&self) -> bool {
        self.pool.family == "claude" && (self.path)().is_ok_and(|path| path == EnginePath::Cli)
    }

    pub fn new(inner: Arc<dyn EngineDriver>, pool: Arc<Pool>, program: String) -> Self {
        // A caller that builds the ACP pool directly gets the host's default agent entry
        // from the program it named; the engine manager passes the known engine's shape
        // through `for_acp` instead.
        let acp = if pool.family == "acp" {
            Some(HostAcpAgent::new(
                "default",
                program.clone(),
                Vec::new(),
                Vec::new(),
                None,
            ))
        } else {
            None
        };
        Self {
            inner,
            pool,
            program,
            args: Vec::new(),
            acp,
            path: always_sdk(),
            has_saved_key: None,
            cursor_auth_dir: None,
            claude_task_tools: false,
            opencode_handshake: Arc::new(std::sync::Mutex::new(None)),
            auto_compact_window: None,
            instance_id: None,
            claude_config_dir: None,
            claude_base_url: None,
            claude_router_token: None,
            instance_env: InstanceEnv::default(),
            #[cfg(test)]
            history_root: None,
        }
    }

    /// The ACP family, whose agent the core resolved before the host starts it.
    pub fn for_acp(inner: Arc<dyn EngineDriver>, pool: Arc<Pool>, agent: HostAcpAgent) -> Self {
        Self {
            inner,
            pool,
            program: String::new(),
            args: Vec::new(),
            acp: Some(agent),
            path: always_sdk(),
            has_saved_key: None,
            cursor_auth_dir: None,
            claude_task_tools: false,
            opencode_handshake: Arc::new(std::sync::Mutex::new(None)),
            auto_compact_window: None,
            instance_id: None,
            claude_config_dir: None,
            claude_base_url: None,
            claude_router_token: None,
            instance_env: InstanceEnv::default(),
            #[cfg(test)]
            history_root: None,
        }
    }

    /// Checks whether a credential is saved in the OS keychain without reading the secret.
    #[must_use]
    pub fn with_saved_key(mut self, has_saved_key: SavedKeyCheck) -> Self {
        self.has_saved_key = Some(has_saved_key);
        self
    }

    /// Sets the `<data_dir>/cursor-auth` root for checking Option B browser auth presence.
    #[must_use]
    pub fn with_cursor_auth_dir(mut self, dir: PathBuf) -> Self {
        self.cursor_auth_dir = Some(dir);
        self
    }

    /// The launch arguments the person configured for the program.
    #[must_use]
    pub fn with_args(mut self, args: Vec<String>) -> Self {
        self.args = args;
        self
    }

    /// Lets the person's setting pick the path for each run.
    #[must_use]
    pub fn with_path(mut self, path: PathSetting) -> Self {
        self.path = path;
        self
    }

    /// Sets the person's opt-in to Claude's modern task tools for SDK runs.
    #[must_use]
    pub fn with_claude_task_tools(mut self, enabled: bool) -> Self {
        self.claude_task_tools = enabled;
        self
    }

    /// Sets the optional auto-compact token window for Claude SDK runs.
    #[must_use]
    pub fn with_auto_compact_window(mut self, window: Option<u32>) -> Self {
        self.auto_compact_window = window;
        self
    }

    /// Sets the named `ProviderInstance` id when this driver serves a named instance.
    #[must_use]
    pub fn with_instance_id(mut self, instance_id: Option<String>) -> Self {
        self.instance_id = instance_id;
        self
    }

    /// Wraps a named Cursor `ProviderInstance` in a `HostDriver` sharing this family's pool
    /// while carrying its `instance_id`, `cursor_auth_dir`, program, arguments, and filtered env.
    pub(super) fn cursor_instance_with_env(
        &self,
        instance: &orbyn_contracts::ProviderInstance,
        env: InstanceEnv,
    ) -> Arc<dyn EngineDriver> {
        let known = crate::agents::engines::known::known_engine("cursor");
        let base_name = self.inner.descriptor().name;
        let program = instance
            .program
            .clone()
            .unwrap_or_else(|| self.program.clone());
        let mut custom = known.map_or_else(
            || orbyn_contracts::CustomEngine {
                id: instance.id.clone(),
                name: base_name.clone(),
                tier: orbyn_contracts::EngineTier::Acp,
                target: program.clone(),
                args: self.args.clone(),
            },
            |known| known.as_custom_for(&program),
        );
        custom.id.clone_from(&instance.id);
        custom.name = instance.name.clone().unwrap_or(base_name);
        custom.args.extend(instance.args.iter().cloned());
        custom.args.extend(instance.launch_args.iter().cloned());
        let inner: Arc<dyn EngineDriver> = match known {
            Some(known) => Arc::new(crate::agents::driver::acp::AcpDriver::known(custom, known)),
            None => Arc::new(crate::agents::driver::acp::AcpDriver::new(custom)),
        };
        let mut driver = HostDriver::new(inner, self.pool.clone(), program)
            .with_path(self.path.clone())
            .with_instance_id(Some(instance.id.clone()))
            .with_instance_env(env);
        if let Some(has_saved_key) = &self.has_saved_key {
            driver = driver.with_saved_key(has_saved_key.clone());
        }
        if let Some(dir) = &self.cursor_auth_dir {
            driver = driver.with_cursor_auth_dir(dir.clone());
        }
        Arc::new(driver)
    }

    /// Wraps a named `pi`, `muse`, or `opencode` `ProviderInstance` in a `HostDriver` sharing
    /// this family's pool while carrying its program, arguments, `instance_id`, and `InstanceEnv`.
    pub(super) fn hosted_family_instance(
        &self,
        family: &str,
        instance: &orbyn_contracts::ProviderInstance,
        env: InstanceEnv,
    ) -> Arc<dyn EngineDriver> {
        let program = instance
            .program
            .clone()
            .unwrap_or_else(|| self.program.clone());
        let mut args = self.args.clone();
        args.extend(instance.args.iter().cloned());
        args.extend(instance.launch_args.iter().cloned());
        let inner = self
            .inner
            .instance_with_env(instance, env.clone())
            .unwrap_or_else(|| {
                let known = crate::agents::engines::known::known_engine(family);
                let base_name = self.inner.descriptor().name;
                let mut custom = known.map_or_else(
                    || orbyn_contracts::CustomEngine {
                        id: instance.id.clone(),
                        name: base_name.clone(),
                        tier: orbyn_contracts::EngineTier::Acp,
                        target: program.clone(),
                        args: self.args.clone(),
                    },
                    |known| known.as_custom_for(&program),
                );
                custom.id.clone_from(&instance.id);
                custom.name = instance.name.clone().unwrap_or(base_name);
                custom.args.extend(instance.args.iter().cloned());
                custom.args.extend(instance.launch_args.iter().cloned());
                let acp = match known {
                    Some(known) => crate::agents::driver::acp::AcpDriver::known(custom, known),
                    None => crate::agents::driver::acp::AcpDriver::new(custom),
                };
                Arc::new(acp.with_launch_env(env.plain.clone()))
            });
        Arc::new(
            HostDriver::new(inner, self.pool.clone(), program)
                .with_args(args)
                .with_path(self.path.clone())
                .with_instance_id(Some(instance.id.clone()))
                .with_instance_env(env),
        )
    }

    /// Sets per-instance Claude account and router configuration for SDK runs.
    #[must_use]
    pub fn with_claude_instance(
        mut self,
        instance_id: Option<String>,
        config_dir: Option<String>,
        base_url: Option<String>,
    ) -> Self {
        self.instance_id = instance_id;
        self.claude_config_dir = config_dir;
        self.claude_base_url = base_url;
        self
    }

    /// Sets the keychain lookup used for `ANTHROPIC_AUTH_TOKEN` on unconfined router runs.
    #[must_use]
    pub fn with_claude_router_token(mut self, lookup: RouterTokenLookup) -> Self {
        self.claude_router_token = Some(lookup);
        self
    }

    /// Sets the named connection's environment and bound keychain secrets for its Claude
    /// SDK child process.
    #[must_use]
    pub fn with_instance_env(mut self, env: InstanceEnv) -> Self {
        self.instance_env = env;
        self
    }

    /// Reads Claude history from `root` instead of the person's folder, for a test fixture.
    #[cfg(test)]
    #[must_use]
    pub fn with_history_root(mut self, root: PathBuf) -> Self {
        self.history_root = Some(root);
        self
    }

    pub fn pool(&self) -> &Arc<Pool> {
        &self.pool
    }

    pub async fn host_status(&self) -> HostStatus {
        self.pool.status().await
    }

    /// The path of the person's engine, for families that drive one.
    pub(super) fn engine_path(&self) -> Result<Option<PathBuf>> {
        if self.pool.family == "claude" {
            return Ok(Some(resolve_engine(&self.program)?.program));
        }
        Ok(None)
    }

    /// Probes the engine, checking bundled `@cursor/sdk` and passive Cursor login state when `family == "cursor"`.
    pub(super) async fn probe_with_cursor_key(&self, has_cursor_key: bool) -> EngineProbe {
        if self.pool.family == "cursor" {
            let mut probe = EngineProbe::default();
            let host_status = self.pool.status().await;
            let host_program = self.pool.program();
            if !host_status.sdk_missing
                && host_program.is_file()
                && has_bundled_cursor_sdk(host_program)
            {
                probe.path = Some(host_program.to_path_buf());
            }
            probe.problem = self.pool.state().problem();
            // Hosted Cursor runs @cursor/sdk and API key storage, never `cursor-agent login`.
            probe.sign_in_command = None;
            probe.auth = Some(if probe.path.is_some() {
                if has_cursor_key {
                    orbyn_contracts::AuthState::LoggedIn
                } else {
                    orbyn_contracts::AuthState::LoggedOut
                }
            } else {
                orbyn_contracts::AuthState::Unknown
            });
            return probe;
        }

        let mut probe = self.inner.probe().await;
        if probe.problem.is_none() {
            probe.problem = self.pool.state().problem();
        }
        probe
    }

    /// Whether `family` carries `spec.context` in its own `open`/`send` options channel.
    /// Only Claude does (`options::claude` passes `spec.context` in `sdk.systemPrompt.append`).
    /// Every other hosted family (`acp`, `cursor`, `muse`, `pi`, `opencode`, and any future
    /// family without a dedicated context channel) sends `spec.prompt` on non-compact turns so
    /// workspace context, `<chief_of_staff_coordinator>`, handoffs and held Crew messages are
    /// never silently dropped.
    pub(super) fn family_carries_context_in_options(family: &str) -> bool {
        match family {
            "claude" => true,
            "acp" | "cursor" | "muse" | "pi" | "opencode" | "fake" => false,
            _ => false,
        }
    }

    /// The turn's text. Orbyn's context goes in the system prompt (`options`) for the families that
    /// carry one (`claude`); every other hosted family receives `spec.prompt` (which prepends
    /// `spec.context`) whenever context is non-empty.
    /// `/compact` runs a compaction command rather than a prompt, so it goes as the user prompt alone.
    pub(super) fn message<'a>(family: &str, spec: &'a RunSpec) -> &'a str {
        if !Self::family_carries_context_in_options(family)
            && spec.kind != RunKind::Compact
            && !spec.context.trim().is_empty()
        {
            &spec.prompt
        } else {
            &spec.user_prompt
        }
    }
}
