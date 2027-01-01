//! Assembles the core from its parts and owns process-wide startup rules.

mod config;
mod crew_runtime;
mod facade;
pub(crate) mod kernel;
mod owner_lock;
mod planner;
mod threads;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::agents::driver::codex::{auth::CodexAuthDesk, runtime::shadow_home_dir};
use crate::agents::engines::EngineManager;
use crate::agents::usage::UsageCenter;
use crate::browser::preview::PreviewManager;
use crate::conversation::questions::QuestionDesk;
use crate::conversation::runs::{RunManager, RunServices};
use crate::error::{CoreError, Result};
use crate::governance::approvals::ApprovalGate;
use crate::governance::computer::{ComputerBackend, ComputerConfig, ComputerGateway, LocalBackend};
use crate::host::{ide::IdeState, shell::ShellBridge, terminal::TerminalManager};
use crate::operations::updates::UpdateCenter;
use crate::project::{project_setup::SetupManager, projects::ClonePool, workspace::Workspace};
use crate::store::{Recovery, Store};
use crate::tools::mcp::McpService;
use crate::tools::skills::SkillService;
use crate::util::new_id;

pub use config::{
    CoreConfig, DEFAULT_APPROVAL_TIMEOUT, default_data_dir, remove_service_handle_if_owned,
};

use crew_runtime::CrewRuntime;
use owner_lock::{OwnerLock, clean_stale_run_dirs, restrict_data_dir, take_owner_lock};

pub struct Core {
    planner: planner::Planner,
    pub config: CoreConfig,
    pub timings: Arc<crate::operations::local_trace::LocalTrace>,
    pub store: Arc<Store>,
    pub gate: Arc<ApprovalGate>,
    pub questions: Arc<QuestionDesk>,
    pub engines: Arc<EngineManager>,
    pub workspace: Arc<Workspace>,
    pub skills: Arc<SkillService>,
    pub computer: Arc<ComputerGateway>,
    pub voice: Arc<crate::plugins::voice::VoiceService>,
    pub mcp: Arc<McpService>,
    pub runs: Arc<RunManager>,
    pub terminals: Arc<TerminalManager>,
    /// Code shells never share a namespace or command history with a thread.
    pub(crate) code_terminals: Arc<TerminalManager>,
    pub(crate) setups: Arc<SetupManager>,
    pub updates: Arc<UpdateCenter>,
    pub shell: Arc<ShellBridge>,
    /// In-memory ADE ↔ IDE mode state and handoff coordinator (`host::ide`).
    pub(crate) ide: IdeState,
    /// W10: one active waiting item per terminal, with the per-thread and
    /// per-service caps, so a clear can name an item another watcher dropped.
    pub(crate) attention: Arc<crate::agents::attention::AttentionHub>,
    /// A person's approvals given in the desktop app, in memory only.
    pub(crate) presence: crate::host::presence::PresenceBook,
    pub usage: Arc<UsageCenter>,
    pub clones: ClonePool,
    pub previews: Arc<PreviewManager>,
    /// Local AVDs and simulators, their actions and one writer per device (`devices`).
    pub devices: Arc<crate::devices::Devices>,
    /// For requests a person asked for, such as reading the ACP registry.
    pub http: reqwest::Client,
    pub codex_auth: Arc<CodexAuthDesk>,
    pub recovery: Recovery,
    pub(crate) keybinding_writer: Arc<Mutex<()>>,
    /// Settings that follow the person across computers; inactive under the `Off` gate.
    pub account: Arc<crate::account::AccountCenter>,
    /// Pull request details asked of GitHub, reused while a pull request is unchanged.
    pub(crate) pull_details: Mutex<crate::source_control::forge::cache::DetailCache>,
    /// Pull request and forge reads answered from the last known value, refreshed in the
    /// background: asking a forge costs a process and a round trip.
    pub(crate) scm_reads: Arc<crate::source_control::scm::read_cache::ScmReads>,
    /// What each engine's tools check last said, served at once while it is asked again.
    pub(crate) health_reads: crate::util::swr::Swr<orbyn_contracts::DependencyHealth>,
    /// The project scope catalog's observations, shared by the settings reads that
    /// ask together. No answer is kept between calls (`project_scopes`).
    pub(crate) project_scope_reads: crate::util::swr::Swr<orbyn_contracts::ProjectScopeCatalog>,
    /// The explorer's worktree lists and Git statuses, served from the last known value.
    pub explorer: Arc<crate::project::explorer::ExplorerReads>,
    /// What the scope catalog last observed of each project folder's Git identity, kept
    /// while the files that decided it hold (`project_scopes::git_facts`).
    pub(crate) scope_git: Arc<crate::project::project_scopes::git_facts::ScopeGitFacts>,
    pub(crate) tool_reads: crate::util::swr::Swr<Option<orbyn_contracts::EngineTools>>,
    pub(crate) tool_lists: Mutex<crate::agents::engine_tools::ToolsCache>,
    /// What each engine id's tools check keeps between calls: one per id, because an engine
    /// instance is a new driver on every lookup.
    pub(crate) tool_probes:
        Mutex<std::collections::HashMap<String, Arc<crate::agents::tools_report::ToolsProbe>>>,
    /// Shared provider readiness records: one probe in flight per engine, late account answers
    /// discarded. Served to every picker and Crew setup from the same answer.
    pub(crate) readiness: Mutex<crate::agents::readiness::ReadinessLedger>,
    /// Fences a cleanup pass (write) from thread creation that makes a worktree (read).
    /// Lock order: creation takes the read side and never awaits the write side; a pass
    /// takes the write side for its whole pass and never creates a thread.
    pub(crate) cleanup_policy_gate: tokio::sync::RwLock<()>,
    /// One workspace restore at a time: a second one could snapshot the folders the first has already moved and not
    /// the rest, recording half a restore as the point to come back to.
    pub(crate) workspace_restores: tokio::sync::Mutex<()>,
    /// Crew Preview runtime locks, schedulers, channel state, and test hooks (`app::crew_runtime`).
    pub(crate) crew: CrewRuntime,
    /// Compiled Kernel registry (pilot): registered read queries activated lazily on first use;
    /// the original implementations remain the fallback (`app::kernel`).
    pub(crate) kernel: crate::plugins::kernel::Registry,
    /// Code Mode: the live and finished script runs (`tools::mcp::code`).
    pub(crate) code_runs: crate::tools::mcp::code::CodeRuns,
    /// Issue trackers: the keychain tokens, the sources and a short read cache (`issues`).
    pub(crate) issues: crate::issues::IssueDesk,
    /// Project repositories: the clones in flight (`repos`).
    pub(crate) repos: crate::repos::RepoDesk,
    /// Engine API keys, kept in the OS keychain only (`credentials`).
    pub(crate) credentials: crate::credentials::Credentials,
    /// Optional organization billing admin API keys, stored under their own keychain service.
    pub(crate) org_billing_credentials: crate::credentials::Credentials,
    /// Option B Antigravity profile isolation, 4-method auth, and managed runtime.
    pub antigravity: Arc<crate::agents::antigravity::AntigravityManager>,
    /// Persistent direct harness provider profiles and inherited model selections.
    pub harness_connections: Arc<crate::agents::driver::harness::HarnessConnectionsManager>,
    /// Personal-library environment-set values, kept in the OS keychain only, in their own service (`credentials::env_sets`).
    pub(crate) env_sets: crate::credentials::EnvSets,
    /// 100% local encrypted Vault (XChaCha20-Poly1305 + Keychain/0600 keyfile master key).
    pub(crate) vault: Arc<crate::credentials::VaultService>,
    /// Pushes published global `default_theme` changes to streaming environment subscribers.
    pub(crate) environment_theme_tx:
        tokio::sync::watch::Sender<Option<orbyn_contracts::EnvironmentTheme>>,
    /// Scheduled automation runtime guards (in-flight dedupe, prerequisite timeout/cancel).
    pub(crate) automations: crate::conversation::automations::AutomationRuntime,
    _lock: OwnerLock,
}

impl Core {
    /// Opens the data directory, takes its owner lock and fences dead owners.
    pub fn open(config: CoreConfig) -> Result<Self> {
        let shell = Arc::new(ShellBridge::default());
        let backend: Arc<dyn ComputerBackend> = Arc::new(
            LocalBackend::new(ComputerConfig {
                desktop_program: config.desktop_program.clone(),
                browser_path: config.browser_path.clone(),
                profile_dir: config.data_dir.join("browser-profile"),
                headless: config.browser_headless,
                in_process_gpu: config.browser_in_process_gpu,
            })
            .with_shell(shell.clone()),
        );
        Self::open_with_parts(config, backend, shell)
    }

    pub fn open_with(config: CoreConfig, backend: Arc<dyn ComputerBackend>) -> Result<Self> {
        Self::open_with_parts(config, backend, Arc::new(ShellBridge::default()))
    }

    fn open_with_parts(
        config: CoreConfig,
        backend: Arc<dyn ComputerBackend>,
        shell: Arc<ShellBridge>,
    ) -> Result<Self> {
        std::fs::create_dir_all(&config.data_dir)?;
        restrict_data_dir(&config.data_dir);
        let lock = take_owner_lock(&config.data_dir)?;
        let timings = crate::operations::local_trace::LocalTrace::open(&config.data_dir)?;
        // A new epoch per process start fences anything the last process left.
        let epoch = new_id();
        let store = Arc::new(Store::open(&config.data_dir.join("orbyn.sqlite3"), epoch)?);
        let recovery = store.recover()?;
        if recovery != Recovery::default() {
            tracing::info!(?recovery, "recovered runs from a previous process");
        }
        let gate = Arc::new(ApprovalGate::new(store.clone(), config.approval_timeout));
        let questions = Arc::new(QuestionDesk::new(store.clone(), config.approval_timeout));
        let terminals = Arc::new(TerminalManager::with_blocks(
            crate::operations::host_facade::terminal_block_store(store.clone()),
        ));
        let setups = Arc::new(SetupManager::new(store.clone())?);
        let http = reqwest::Client::builder()
            .user_agent(concat!("orbyn/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| CoreError::Internal(error.to_string()))?;
        let credentials = Self::system_credentials();
        let harness_backend = if cfg!(debug_assertions) {
            Self::issue_credentials().backend().clone()
        } else {
            credentials.backend().clone()
        };
        let harness_credentials: Arc<
            dyn crate::agents::driver::harness::HarnessCredentialResolver,
        > = Arc::new(
            crate::agents::driver::harness::credentials::LocalHarnessCredentialResolver::new(
                &config.data_dir,
                crate::credentials::InstanceSecrets::new(
                    harness_backend,
                    crate::credentials::default_instance_env_service(),
                ),
            ),
        );
        let harness_connections = Arc::new(
            crate::agents::driver::harness::HarnessConnectionsManager::new(
                store.clone(),
                Arc::clone(&harness_credentials),
            ),
        );
        let _ = harness_connections.hydrate_bound_credentials();
        let mut engine_config = config.engines.clone();
        engine_config.cache_dir = Some(config.data_dir.join("model-cache"));
        engine_config.cursor_auth_dir = Some(config.data_dir.join("cursor-auth"));
        engine_config.approval_timeout = config.approval_timeout;
        let engines = Arc::new(
            EngineManager::new(
                store.clone(),
                terminals.clone(),
                http.clone(),
                engine_config,
            )
            .with_credentials(credentials.clone())
            .with_instance_secrets(crate::credentials::InstanceSecrets::new(
                credentials.backend().clone(),
                crate::credentials::default_instance_env_service(),
            ))
            .with_harness_connections(harness_connections.clone(), harness_credentials),
        );
        let workspace = Arc::new(Workspace::new(
            store.clone(),
            config.data_dir.clone(),
            config.workspace_url.clone(),
            config.library_bundle.clone(),
        )?);
        let skills = Arc::new(SkillService::new(
            store.clone(),
            workspace.clone(),
            config.data_dir.clone(),
        ));
        let computer = Arc::new(ComputerGateway::new(store.clone(), gate.clone(), backend));
        let voice = Arc::new(crate::plugins::voice::VoiceService::new(&config.data_dir));
        crate::plugins::voice::bind_approval_announcements(&gate, &voice, &store);
        let mcp = Arc::new(McpService::new(
            gate.clone(),
            questions.clone(),
            skills.clone(),
            computer.clone(),
        ));
        let scm_reads: Arc<crate::source_control::scm::read_cache::ScmReads> = Arc::default();
        let explorer: Arc<crate::project::explorer::ExplorerReads> = Arc::default();
        let previews = Arc::new(PreviewManager::default());
        let runs = Arc::new(RunManager::new(RunServices {
            store: store.clone(),
            gate: gate.clone(),
            questions: questions.clone(),
            engines: engines.clone(),
            skills: skills.clone(),
            workspace: workspace.clone(),
            mcp: mcp.clone(),
            base_url: config.base_url.clone(),
            scm_reads: scm_reads.clone(),
            explorer: explorer.clone(),
            data_dir: config.data_dir.clone(),
            runs_dir: config.data_dir.join("runs"),
            renders_dir: crate::conversation::renders::renders_root(&config.data_dir),
            setups: setups.clone(),
            terminals: terminals.clone(),
            previews: previews.clone(),
        }));
        // Sweep pre-existing `.trash-*` dirs and rename non-empty leftover dirs in O(1) for one background delete.
        let mut trash_dirs: Vec<std::path::PathBuf> = std::fs::read_dir(&config.data_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|s| s.starts_with(".trash-"))
            })
            .collect();
        for dir in ["preview-profiles", "runs"] {
            let path = config.data_dir.join(dir);
            if std::fs::remove_dir(&path).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
                let trash = config.data_dir.join(format!(".trash-{}", new_id()));
                if std::fs::rename(&path, &trash).is_ok() {
                    trash_dirs.push(trash);
                } else if dir == "runs" {
                    clean_stale_run_dirs(&path);
                } else {
                    remove_stale_dir(&path);
                }
            }
        }
        if !trash_dirs.is_empty() {
            std::thread::spawn(move || trash_dirs.iter().for_each(|p| remove_stale_dir(p)));
        }
        let usage = Arc::new(UsageCenter::new(&config.data_dir)?);
        let updates = Arc::new(UpdateCenter::new(
            store.clone(),
            workspace.clone(),
            engines.clone(),
            http.clone(),
            config.update_manifest.clone(),
            !config.engines.lookup_latest,
            config
                .update_channel
                .unwrap_or_else(crate::operations::updates::compiled_channel),
        ));
        let keybinding_writer = Arc::new(Mutex::new(()));
        #[cfg(debug_assertions)]
        let devices = Arc::new(
            crate::devices::Devices::new(config.data_dir.clone())
                .with_install_base_url(config.dev_agent_device_install_url.clone()),
        );
        #[cfg(not(debug_assertions))]
        let devices = Arc::new(crate::devices::Devices::new(config.data_dir.clone()));
        let account = Arc::new(crate::account::AccountCenter::new(
            config.account_gate,
            config.account_backend.clone(),
            store.clone(),
            config.data_dir.join("keybindings.json"),
            keybinding_writer.clone(),
        ));
        account.set_host_id(usage.host_id());
        let crew = CrewRuntime::open(&store, config.data_dir.clone())?;
        // Counterexamples executes only through an explicitly configured, capability-verified
        // runner. `ORBYN_COUNTEREXAMPLES_RUNNER` is the service's way to name one; no default is
        // chosen and a missing runner can never produce a pass.
        let counterexamples_runner = config.counterexamples_runner.clone().or_else(|| {
            std::env::var("ORBYN_COUNTEREXAMPLES_RUNNER")
                .ok()
                .and_then(|value| {
                    crate::crew::counterexamples::CounterexampleRunnerConfig::from_env_value(&value)
                })
        });
        crew.counterexamples.configure(counterexamples_runner);
        let environment_theme_tx = tokio::sync::watch::channel(
            crate::settings::environment::read_environment_theme(&store)
                .ok()
                .flatten(),
        )
        .0;
        account.set_environment_theme_tx(environment_theme_tx.clone());
        let antigravity = Arc::new(crate::agents::antigravity::AntigravityManager::new(
            config.data_dir.clone(),
            store.clone(),
            credentials.clone(),
            http.clone(),
        ));
        let kernel = kernel::build(&config.kernel_reads);
        let vault = Arc::new(Self::build_vault_service(
            store.clone(),
            &config.data_dir,
            credentials.backend().clone(),
        ));
        let core = Self {
            planner: planner::Planner::default(),
            config,
            timings,
            store,
            gate,
            questions,
            engines,
            workspace,
            skills,
            computer,
            voice,
            mcp,
            runs,
            terminals,
            code_terminals: Arc::default(),
            setups,
            updates,
            shell,
            ide: IdeState::from_env(),
            attention: Arc::default(),
            presence: crate::host::presence::PresenceBook::default(),
            usage,
            clones: ClonePool::default(),
            previews,
            devices,
            http,
            codex_auth: Arc::new(CodexAuthDesk::new()),
            recovery,
            keybinding_writer,
            account,
            pull_details: Mutex::new(Default::default()),
            scm_reads,
            explorer,
            scope_git: Arc::new(
                crate::project::project_scopes::git_facts::ScopeGitFacts::default(),
            ),
            health_reads: crate::util::swr::Swr::<orbyn_contracts::DependencyHealth>::new(
                crate::operations::health::HEALTH_FRESH,
                crate::operations::health::HEALTH_MAX_AGE,
                2,
            )
            .same_as(crate::operations::health::same_health),
            // Concurrent identical scope reads share one observation; a completed one is
            // never served, so every settings read still observes the workspace now.
            project_scope_reads:
                crate::util::swr::Swr::<orbyn_contracts::ProjectScopeCatalog>::new(
                    Duration::ZERO,
                    Duration::ZERO,
                    8,
                )
                .keeping(|_| false),
            tool_reads: crate::util::swr::Swr::<Option<orbyn_contracts::EngineTools>>::new(
                crate::agents::engine_tools::TOOLS_FRESH,
                crate::agents::engine_tools::TOOLS_MAX_AGE,
                64,
            )
            .keeping(|tools| tools.as_ref().is_none_or(|tools| tools.error.is_none()))
            .same_as(|old, new| match (old, new) {
                (Some(old), Some(new)) => {
                    let mut new = new.clone();
                    new.checked_at.clone_from(&old.checked_at);
                    *old == new
                }
                (old, new) => old == new,
            }),
            tool_lists: Mutex::new(Default::default()),
            tool_probes: Mutex::new(Default::default()),
            readiness: Mutex::new(Default::default()),
            cleanup_policy_gate: tokio::sync::RwLock::new(()),
            workspace_restores: tokio::sync::Mutex::new(()),
            crew,
            kernel,
            code_runs: crate::tools::mcp::code::CodeRuns::new(),
            issues: crate::issues::IssueDesk::new(Self::issue_credentials()),
            repos: crate::repos::RepoDesk::default(),
            automations: crate::conversation::automations::AutomationRuntime::default(),
            credentials,
            org_billing_credentials: Self::issue_credentials(),
            antigravity,
            harness_connections,
            env_sets: Self::issue_env_sets(),
            vault,
            environment_theme_tx,
            _lock: lock,
        };
        // Populate in-memory redaction needles from any existing encrypted Vault items.
        if let Err(error) = core.vault.sync_redaction_needles() {
            tracing::warn!(%error, "local vault redaction needle sync skipped at startup");
        }
        // No verification is alive yet, so a Crew claim found now is from one that died. Cleared
        // here, before any run can end and claim another.
        core.store.clear_crew_claims()?;
        // A Codex worker's home outlives no task. Anything left from the last process whose
        // task is not live is removed before a new worker can use the folder.
        core.sweep_crew_codex_homes();
        core.crew_backtest_recover();
        core.code_runs_recover();
        core.repos_recover();
        core.compat_recover();
        // Settled here, with nothing left in this function that can fail before the held tasks get their results: a failed open after
        // this commit would leave them with no result and their leases granted, since the next open finds no run to recover.
        let background_starts = core.store.recover_background_starts()?;
        if background_starts.runs > 0 {
            tracing::info!(
                background_starts = background_starts.runs,
                "recovered interrupted background starts"
            );
        }
        for (task, why) in background_starts.held {
            core.settle_held_background_task(task, why);
        }
        core.apply_login_preference()?;
        core.reconcile_autonomous_maintenance_on_startup()?;
        core.wire_changes();
        Ok(core)
    }

    /// Lets every answer kept for later tell the windows, through the shell's event
    /// stream, when a background refresh changed it.
    fn wire_changes(&self) {
        let notify = self.shell.notifier();
        self.scm_reads.set_notify(&notify);
        self.engines.set_notify(&notify);
        self.workspace.set_notify(&notify);
        self.updates.set_notify(&notify);
        self.usage.set_notify(&notify);
        self.account.set_notify(&notify);
        self.explorer.set_notify(&notify);
        self.tool_reads.set_notify(notify.clone());
        self.health_reads.set_notify(notify.clone());
        let engines = Arc::clone(&self.engines);
        self.codex_auth.set_on_changed(Arc::new(move || {
            let engines = Arc::clone(&engines);
            tokio::spawn(async move {
                engines.invalidate().await;
                let _ = engines.statuses(true).await;
            });
        }));
    }

    fn codex_shadow_home(&self, engine_id: &str) -> Option<std::path::PathBuf> {
        (engine_id != "codex").then(|| shadow_home_dir(&self.config.data_dir, engine_id))
    }

    async fn refresh_codex_statuses(&self) {
        self.engines.invalidate().await;
        let _ = self.engines.statuses(true).await;
    }

    pub async fn codex_auth_status(&self, id: &str) -> Result<orbyn_contracts::CodexAuthStatus> {
        let (p, s, e) = (
            self.engines.codex_program(id)?,
            self.codex_shadow_home(id),
            self.engines.codex_auxiliary_env(id),
        );
        Ok(self
            .codex_auth
            .status(id, &p, s.as_deref(), Some(&self.config.data_dir), &e)
            .await)
    }

    pub async fn codex_auth_start(
        &self,
        id: &str,
        req: orbyn_contracts::CodexAuthStartRequest,
    ) -> Result<orbyn_contracts::CodexAuthStatus> {
        let (p, s, e) = (
            self.engines.codex_program(id)?,
            self.codex_shadow_home(id),
            self.engines.codex_auxiliary_env(id),
        );
        let status = self
            .codex_auth
            .start(id, &p, s.as_deref(), Some(&self.config.data_dir), &e, req)
            .await?;
        self.refresh_codex_statuses().await;
        Ok(status)
    }

    pub async fn codex_auth_cancel(&self, id: &str) -> Result<orbyn_contracts::CodexAuthStatus> {
        let (p, s, e) = (
            self.engines.codex_program(id)?,
            self.codex_shadow_home(id),
            self.engines.codex_auxiliary_env(id),
        );
        let status = self
            .codex_auth
            .cancel(id, &p, s.as_deref(), Some(&self.config.data_dir), &e)
            .await?;
        self.refresh_codex_statuses().await;
        Ok(status)
    }

    pub async fn codex_auth_logout(&self, id: &str) -> Result<orbyn_contracts::CodexAuthStatus> {
        let (p, s, e) = (
            self.engines.codex_program(id)?,
            self.codex_shadow_home(id),
            self.engines.codex_auxiliary_env(id),
        );
        let status = self
            .codex_auth
            .logout(id, &p, s.as_deref(), Some(&self.config.data_dir), &e)
            .await?;
        self.refresh_codex_statuses().await;
        Ok(status)
    }

    pub async fn codex_mcp_oauth(
        &self,
        id: &str,
        req: orbyn_contracts::CodexMcpOauthRequest,
    ) -> Result<orbyn_contracts::CodexMcpOauthResponse> {
        let (p, s, e) = (
            self.engines.codex_program(id)?,
            self.codex_shadow_home(id),
            self.engines.codex_auxiliary_env(id),
        );
        self.codex_auth
            .start_mcp_oauth(&p, s.as_deref(), Some(&self.config.data_dir), &e, req)
            .await
    }

    pub async fn codex_install_managed(
        &self,
        engine_id: &str,
    ) -> Result<orbyn_contracts::CodexManagedRuntimeStatus> {
        let _program = self.engines.codex_program(engine_id)?;
        let status = self
            .codex_auth
            .install_managed(engine_id, &self.http, &self.config.data_dir)
            .await?;
        self.refresh_codex_statuses().await;
        Ok(status)
    }
}

fn remove_stale_dir(path: &std::path::Path) {
    if let Err(error) = std::fs::remove_dir_all(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "could not remove stale directory");
    }
}
