//! Engine registry, status and updates. Updates run only through the installer
//! that provably owns the binary, and never while a run is active.

mod catalog;
mod escapes;
pub mod factory;
pub mod host_status;
mod lifecycle;
mod manager;
#[cfg(any(test, feature = "test-support"))]
pub mod stand_in;

pub(crate) use catalog::pi_args;
pub use catalog::{catalog_cache, instances, known, manifest, vendor_pages};
pub use lifecycle::{install, maintenance, notice, outcomes, probe, start_issue, warm};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(test)]
use orbyn_contracts::{AuthState, CustomEngine, EngineTier, InstallerKind};
use orbyn_contracts::{EngineModels, EngineStatus, EngineUpdateProgress};

pub(in crate::agents::engines) use self::escapes::strip_escapes;
#[cfg(test)]
use self::manager::models::MODELS_KEY_CHECK;
use self::manager::models::{CachedModels, MODELS_FRESH, MODELS_MAX_AGE};
#[cfg(test)]
use self::manager::status::compatibility;
#[cfg(test)]
use self::manager::updates::wants_update;
use crate::agents::driver::EngineDriver;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::claude::ClaudeDriver;
use crate::agents::driver::codex::CodexDriver;
#[cfg(test)]
use crate::agents::driver::{ModelCatalog, UpdatePlan};
#[cfg(test)]
use crate::error::{CoreError, Result};
use crate::host::terminal::TerminalManager;
use crate::store::Store;
use catalog::is_builtin_engine;
use catalog_cache::CatalogCache;
use known::known_engine;
use manifest::TestedManifest;

pub use self::manager::gates::{ConfigurationGate, NativeOperation, WarmStart};
pub(crate) use self::manager::updates::Finish;
pub use self::manager::updates::UPDATE_TIMEOUT;

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub claude_program: String,
    pub codex_program: String,
    pub codex_sandbox: String,
    /// A person turned on Claude's modern task tools for the service
    /// (`ORBYN_CLAUDE_TASK_TOOLS=1`). Off by default.
    pub claude_task_tools: bool,
    pub lookup_latest: bool,
    pub update_timeout: Duration,
    /// Automatic known-provider discovery; explicit registrations remain available.
    pub known_engine_ids: Option<Vec<String>>,
    /// Where the last good model lists are kept. `None` keeps them in memory only.
    pub cache_dir: Option<PathBuf>,
    /// How long the service waits for a person to answer an approval. Claude's permission prompt is a long
    /// poll to the service, so its own MCP timeout has to outlast this.
    pub approval_timeout: Duration,
    /// The engine host the desktop shell found, when the service was told to use one.
    pub engine_host: Option<crate::agents::driver::host::HostConfig>,
    /// Where Option B per-instance Cursor browser auth files live (`<data_dir>/cursor-auth`).
    pub cursor_auth_dir: Option<PathBuf>,
    /// Trusted local selector for compiled Kernel driver factories (`ORBYN_KERNEL_DRIVERS`).
    /// Defaults to `Legacy`, which keeps every legacy driver path unchanged.
    pub kernel_drivers: factory::KernelDriverSelector,
    /// Trusted local selector for compiled Kernel provider adapters (`ORBYN_KERNEL_PROVIDERS`).
    pub kernel_providers: crate::agents::providers::adapter::KernelProviderSelector,
    /// Opt-in registration of the scripted `orbyn-harness` test driver
    /// (`ORBYN_HARNESS_SCRIPTED_TEST=1`). Off by default; requires `harness-test-driver`.
    pub harness_scripted_test: bool,
    /// Native Orbyn Harness engine registration (`ORBYN_HARNESS_BETA=0` opts out). Default: true.
    pub harness_beta: bool,
    /// Opt-in registration of the read-only Orbyn Harness local fallback (`None` by default).
    pub harness_readonly_beta: Option<crate::agents::driver::harness::OrbynHarnessConfig>,
    /// Governed coding mode (`ORBYN_HARNESS_CODING_MODE=0` opts out). Default: true.
    pub harness_coding_mode: bool,
    /// Predeclared non-shell verification profiles for coding mode.
    pub harness_verification_profiles:
        Vec<crate::agents::driver::harness::ApprovedVerificationProfile>,
    /// Lead-only Crew delegation policy (`ORBYN_HARNESS_CREW_DELEGATION=0` opts out).
    pub harness_crew_delegation:
        Option<crate::agents::driver::harness::crew_delegation::CrewDelegationPolicy>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        use crate::agents::driver::harness::default_crew_delegation_policy;
        Self {
            claude_program: "claude".into(),
            codex_program: "codex".into(),
            codex_sandbox: "workspace-write".into(),
            claude_task_tools: false,
            lookup_latest: true,
            update_timeout: UPDATE_TIMEOUT,
            known_engine_ids: None,
            cache_dir: None,
            approval_timeout: crate::app::DEFAULT_APPROVAL_TIMEOUT,
            engine_host: None,
            cursor_auth_dir: None,
            kernel_drivers: factory::KernelDriverSelector::Legacy,
            kernel_providers: crate::agents::providers::adapter::KernelProviderSelector::Legacy,
            harness_scripted_test: false,
            harness_beta: true,
            harness_readonly_beta: None,
            harness_coding_mode: true,
            harness_verification_profiles: Vec::new(),
            harness_crew_delegation: Some(default_crew_delegation_policy()),
        }
    }
}

/// On-demand variant probe answers, keyed by (connection, model), with the time they ran.
type VariantProbes = HashMap<(String, String), (Option<orbyn_contracts::ModelOption>, Instant)>;

pub struct EngineManager {
    store: Arc<Store>,
    credentials: Mutex<crate::credentials::Credentials>,
    /// Per-instance keychain secrets, released to a spawn only while their endpoint binding matches.
    instance_secrets: Mutex<crate::credentials::InstanceSecrets>,
    terminals: Arc<TerminalManager>,
    http: reqwest::Client,
    config: EngineConfig,
    manifest: TestedManifest,
    drivers: Mutex<Vec<DriverSlot>>,
    driver_registry: factory::DriverFactoryRegistry,
    provider_registry: crate::agents::providers::adapter::ProviderAdapterRegistry,
    /// The engine host's pools, when the service uses the host.
    host: Option<Arc<crate::agents::driver::host::HostHub>>,
    /// Engines being updated. This lock also serializes the admission check
    /// against the update check, so neither can slip past the other.
    updating: Mutex<HashSet<String>>,
    /// Short native-session operations and run startup. Configuration and updates
    /// cannot replace the command until the operation has settled.
    native_operations: Arc<Mutex<HashSet<String>>>,
    installer_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    statuses: tokio::sync::Mutex<Option<Vec<EngineStatus>>>,
    models: tokio::sync::Mutex<HashMap<String, CachedModels>>,
    /// What `models` answers from while a fresher list is read in the background, so a
    /// screen or a turn never waits on an engine's process.
    model_reads: crate::util::swr::Swr<EngineModels>,
    /// Counts what changes an engine's status: an update starting or ending, a changed
    /// engine set. What shows engine status (the update status) follows it.
    changes: tokio::sync::watch::Sender<u64>,
    /// The last good list of each engine, for checks that cannot wait for an engine.
    known_models: Mutex<HashMap<String, EngineModels>>,
    /// On-demand model variant probes, keyed by (connection, model), with the time they ran.
    /// Bounded and time-limited; cleared when an engine set, update or sign-in changes.
    variant_probes: Mutex<VariantProbes>,
    /// Serializes on-demand probes so a burst of reads never fans out into many ACP processes.
    probe_gate: tokio::sync::Mutex<()>,
    /// The same lists on disk, so a restart keeps what the engine last said.
    catalog: CatalogCache,
    /// Processes started ahead of each thread's next turn, by thread.
    warm: Mutex<HashMap<String, warm::WarmEntry>>,
    /// Warm processes being started. An update cannot begin while any is.
    warming: Arc<Mutex<usize>>,
    /// Each step of an update while it runs. Nothing is kept for a late listener.
    progress: tokio::sync::broadcast::Sender<EngineUpdateProgress>,
}

struct DriverSlot {
    current: Arc<dyn EngineDriver>,
    legacy: Option<Arc<dyn EngineDriver>>,
    registered: bool,
}

impl EngineManager {
    pub fn new(
        store: Arc<Store>,
        terminals: Arc<TerminalManager>,
        http: reqwest::Client,
        config: EngineConfig,
    ) -> Self {
        let host = config.engine_host.as_ref().map(|host| {
            Arc::new(
                crate::agents::driver::host::HostHub::new_with_cursor_auth_dir(
                    host,
                    config.cursor_auth_dir.as_deref(),
                ),
            )
        });
        let claude: Arc<dyn EngineDriver> = Arc::new(
            ClaudeDriver::new(config.claude_program.clone(), config.approval_timeout)
                .with_task_tools(config.claude_task_tools),
        );
        let data_dir = config
            .cache_dir
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_path_buf);
        let mut builtins: Vec<Arc<dyn EngineDriver>> = vec![
            claude,
            Arc::new(
                CodexDriver::new(config.codex_program.clone(), config.codex_sandbox.clone())
                    .with_data_dir(data_dir),
            ),
        ];
        // Cursor runs through the host by default; when its flag is off or it is filtered out,
        // the known ACP engine handles discovery if installed.
        let cursor_allowed = config
            .known_engine_ids
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == "cursor"));
        if cursor_allowed
            && let Some(hub) = host.as_ref().filter(|hub| hub.runs_on_host("cursor"))
            && let Some(known) = known_engine("cursor")
        {
            let rust: Arc<dyn EngineDriver> = Arc::new(AcpDriver::known(known.as_custom(), known));
            builtins.push(
                hub.wrap(
                    "cursor",
                    rust,
                    known
                        .programs
                        .first()
                        .copied()
                        .unwrap_or("cursor-agent")
                        .to_owned(),
                ),
            );
        }
        let mut drivers: Vec<DriverSlot> = builtins
            .into_iter()
            .map(|driver| DriverSlot {
                legacy: Some(Arc::clone(&driver)),
                current: driver,
                registered: false,
            })
            .collect();
        if let Some(harness_cfg) = config.harness_readonly_beta.as_ref() {
            let id = crate::agents::driver::harness::ORBYN_HARNESS_ENGINE_ID;
            let collides = drivers.iter().any(|s| s.current.descriptor().id == id)
                || store
                    .list_custom_engines()
                    .map_or(true, |r| r.iter().any(|row| row.id == id));
            if collides {
                tracing::warn!(
                    engine_id = id,
                    "custom or existing engine already uses '{id}'; skipping Orbyn Harness registration"
                );
            } else {
                match crate::agents::driver::harness::OrbynHarnessDriver::new(
                    harness_cfg.clone(),
                    Arc::clone(&store),
                ) {
                    Ok(driver) => {
                        let coding = config.harness_coding_mode || harness_cfg.coding_enabled;
                        let profiles = if harness_cfg.verification_profiles.is_empty() {
                            config.harness_verification_profiles.clone()
                        } else {
                            harness_cfg.verification_profiles.clone()
                        };
                        let crew = harness_cfg
                            .crew_delegation
                            .clone()
                            .or_else(|| config.harness_crew_delegation.clone());
                        let driver = driver
                            .with_coding_enabled(coding)
                            .with_verification_profiles(profiles)
                            .with_crew_delegation(crew);
                        drivers.push(DriverSlot {
                            current: Arc::new(driver),
                            legacy: None,
                            registered: true,
                        });
                    }
                    Err(err) => {
                        tracing::warn!(engine_id = id, error = %err, "invalid Orbyn Harness configuration; skipping")
                    }
                }
            }
        }
        if config.harness_scripted_test {
            #[cfg(any(test, feature = "harness-test-driver"))]
            {
                let id = crate::agents::driver::harness::SCRIPTED_HARNESS_ID;
                let collides = drivers
                    .iter()
                    .any(|slot| slot.current.descriptor().id == id)
                    || store
                        .list_custom_engines()
                        .is_ok_and(|rows| rows.iter().any(|row| row.id == id));
                if !collides {
                    drivers.push(DriverSlot {
                        current: Arc::new(
                            crate::agents::driver::harness::ScriptedHarnessDriver::from_prompt_directives()
                                .with_store(Arc::clone(&store)),
                        ),
                        legacy: None,
                        registered: true,
                    });
                }
            }
            #[cfg(not(any(test, feature = "harness-test-driver")))]
            {
                tracing::warn!(
                    "ORBYN_HARNESS_SCRIPTED_TEST is set, but orbyn-core was built without the harness-test-driver feature; skipping registration"
                );
            }
        }
        let driver_registry =
            factory::DriverFactoryRegistry::shipped(config.kernel_drivers.clone());
        let provider_registry = crate::agents::providers::adapter::ProviderAdapterRegistry::shipped(
            config.kernel_providers.clone(),
        );
        Self {
            catalog: CatalogCache::new(config.cache_dir.clone()),
            store,
            credentials: Mutex::new(crate::credentials::Credentials::system(
                crate::credentials::default_service(),
            )),
            instance_secrets: Mutex::new(crate::credentials::InstanceSecrets::system(
                crate::credentials::default_instance_env_service(),
            )),
            terminals,
            http,
            config,
            manifest: TestedManifest::embedded(),
            drivers: Mutex::new(drivers),
            driver_registry,
            provider_registry,
            host,
            updating: Mutex::new(HashSet::new()),
            native_operations: Arc::default(),
            installer_locks: Mutex::new(HashMap::new()),
            warm: Mutex::new(HashMap::new()),
            warming: Arc::new(Mutex::new(0)),
            progress: tokio::sync::broadcast::channel(256).0,
            statuses: tokio::sync::Mutex::new(None),
            models: tokio::sync::Mutex::new(HashMap::new()),
            model_reads: crate::util::swr::Swr::<EngineModels>::new(
                MODELS_FRESH,
                MODELS_MAX_AGE,
                64,
            )
            .keeping(|models| models.error.is_none() || models.fallback)
            .same_as(|old, new| {
                let mut new = new.clone();
                new.checked_at.clone_from(&old.checked_at);
                *old == new
            }),
            known_models: Mutex::new(HashMap::new()),
            variant_probes: Mutex::new(HashMap::new()),
            probe_gate: tokio::sync::Mutex::new(()),
            changes: tokio::sync::watch::channel(0).0,
        }
    }

    /// Replaces the credential store used by custom engine drivers (e.g., Core's shared store or test memory).
    pub(crate) fn with_credentials(self, credentials: crate::credentials::Credentials) -> Self {
        *lock(&self.credentials) = credentials;
        self
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn set_credentials(&self, credentials: crate::credentials::Credentials) {
        *lock(&self.credentials) = credentials;
    }

    /// Uses the same keychain backend and instance-secret service as the Core's credential store.
    pub(crate) fn with_instance_secrets(
        self,
        secrets: crate::credentials::InstanceSecrets,
    ) -> Self {
        *lock(&self.instance_secrets) = secrets;
        self
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn set_instance_secrets(&self, secrets: crate::credentials::InstanceSecrets) {
        *lock(&self.instance_secrets) = secrets;
    }

    pub(crate) fn credentials(&self) -> crate::credentials::Credentials {
        lock(&self.credentials).clone()
    }

    /// Adds a driver alongside the built-ins (takes precedence over compiled factories).
    pub fn register(&self, driver: Arc<dyn EngineDriver>) {
        lock(&self.drivers).push(DriverSlot {
            current: driver,
            legacy: None,
            registered: true,
        });
    }

    /// Stops new compiled factory and provider-adapter lookups at Core shutdown.
    pub fn shutdown(&self) {
        self.driver_registry.shutdown();
        self.provider_registry.shutdown();
    }

    pub fn with_driver_registry(mut self, registry: factory::DriverFactoryRegistry) -> Self {
        self.config.kernel_drivers = registry.selector().clone();
        self.driver_registry = registry;
        self
    }

    pub fn driver_registry(&self) -> &factory::DriverFactoryRegistry {
        &self.driver_registry
    }

    pub fn provider_registry(&self) -> &crate::agents::providers::adapter::ProviderAdapterRegistry {
        &self.provider_registry
    }

    pub fn force_legacy_providers(&self) {
        self.provider_registry.force_legacy();
    }

    pub fn factory_context(&self) -> factory::DriverFactoryContext<'_> {
        factory::DriverFactoryContext {
            config: &self.config,
            host: self.host.as_deref(),
            terminals: &self.terminals,
            http: &self.http,
            store: &self.store,
            credentials: self.credentials(),
        }
    }

    /// Flips the kill-switch and restores legacy built-in slots for new lookups while
    /// keeping already-opened `Arc<dyn EngineDriver>` handles pinned.
    pub fn force_legacy_drivers(&self) {
        self.driver_registry.force_legacy_for_new_sessions();
        let mut slots = lock(&self.drivers);
        for slot in slots.iter_mut() {
            if let Some(legacy) = &slot.legacy {
                slot.current = Arc::clone(legacy);
            }
        }
    }

    pub(in crate::agents::engines) fn registered_driver(
        &self,
        id: &str,
    ) -> Option<Arc<dyn EngineDriver>> {
        lock(&self.drivers)
            .iter()
            .find(|slot| slot.registered && slot.current.descriptor().id == id)
            .map(|slot| Arc::clone(&slot.current))
    }

    pub(in crate::agents::engines) fn custom_shadow_for_factory(
        &self,
        id: &str,
    ) -> crate::error::Result<Option<orbyn_contracts::CustomEngine>> {
        let hosted = lock(&self.drivers)
            .iter()
            .any(|slot| !slot.registered && slot.current.descriptor().id == id);
        if is_builtin_engine(id) || hosted {
            return Ok(None);
        }
        let rows = self.store.list_custom_engines()?;
        Ok(rows
            .into_iter()
            .find(|e| e.id == id && !is_builtin_engine(&e.id)))
    }

    pub(in crate::agents::engines) fn resolve_custom_driver(
        &self,
        engine: orbyn_contracts::CustomEngine,
    ) -> crate::error::Result<Arc<dyn EngineDriver>> {
        let cf = factory::custom::CUSTOM_FAMILY;
        if !self.driver_registry.is_active_for(cf) {
            return self.custom_driver(engine);
        }
        let p = self.executable_override_for(&engine.id, &engine.id)?;
        let (ctx, base) = (self.factory_context(), engine.id.clone());
        factory::custom::build_driver(&ctx, engine, &base, p.as_deref(), Default::default())
    }

    pub(in crate::agents::engines) fn resolve_factory_base_or_shadow(
        &self,
        id: &str,
        program: Option<&str>,
    ) -> crate::error::Result<Option<Arc<dyn EngineDriver>>> {
        let cf = factory::custom::CUSTOM_FAMILY;
        if !self.driver_registry.is_active_for(cf) && !self.driver_registry.is_active_for(id) {
            return Ok(None);
        }
        if let Some(own) = self.custom_shadow_for_factory(id)? {
            return self.resolve_custom_driver(own).map(Some);
        }
        self.driver_registry
            .resolve_base(id, &self.factory_context(), program)
    }

    pub(in crate::agents::engines) fn resolve_factory_instance(
        &self,
        inst: &orbyn_contracts::ProviderInstance,
    ) -> crate::error::Result<Option<Arc<dyn EngineDriver>>> {
        if self.registered_driver(&inst.driver).is_some() {
            return Ok(None);
        }
        let custom = self.custom_shadow_for_factory(&inst.driver)?.is_some();
        if !custom && !self.driver_registry.is_active_for(&inst.driver) {
            return Ok(None);
        }
        let prog = self.executable_override_for(&inst.id, &inst.driver)?;
        let env = self.instance_launch_env(inst);
        let (r, ctx, p) = (
            &self.driver_registry,
            self.factory_context(),
            prog.as_deref(),
        );
        if custom {
            return r.resolve_custom_instance(inst, &ctx, p, &env);
        }
        r.resolve_instance(inst, &ctx, p, &env)
    }

    pub(in crate::agents::engines) fn active_factory_drivers_with(
        &self,
        custom_ids: &HashSet<String>,
        is_installed: &mut dyn FnMut(&known::KnownEngine) -> bool,
    ) -> crate::error::Result<Vec<Arc<dyn EngineDriver>>> {
        let mut drivers: Vec<Arc<dyn EngineDriver>> = lock(&self.drivers)
            .iter()
            .filter(|slot| slot.registered)
            .map(|slot| Arc::clone(&slot.current))
            .collect();
        let ctx = self.factory_context();
        for family in self.driver_registry.active_families() {
            if drivers.iter().any(|d| d.descriptor().id == family) {
                continue;
            }
            let prog = self.executable_override_for(family, family)?;
            if !self.driver_registry.include_in_base_listing(
                family,
                &ctx,
                prog.is_some(),
                custom_ids,
                is_installed,
            ) {
                continue;
            }
            if let Some(driver) =
                self.driver_registry
                    .resolve_base(family, &ctx, prog.as_deref())?
            {
                drivers.push(driver);
            }
        }
        Ok(drivers)
    }

    /// The Cursor engine-host pool, when the Cursor host is active.
    pub fn cursor_host_pool(&self) -> Option<Arc<crate::agents::driver::host::Pool>> {
        self.host
            .as_ref()
            .and_then(|hub| hub.cursor_pool().cloned())
    }

    /// The active engine host hub, when running with `ORBYN_ENGINE_HOST`.
    pub fn host(&self) -> Option<&crate::agents::driver::host::HostHub> {
        self.host.as_deref()
    }

    /// Resolves the executable program for a Codex base engine or provider instance.
    pub fn codex_program(&self, engine_id: &str) -> crate::error::Result<String> {
        let driver = self.driver(engine_id)?;
        if driver.family() != "codex" {
            return Err(crate::error::CoreError::Invalid(format!(
                "{engine_id} is not a Codex engine."
            )));
        }
        if let Some(program) = self.executable_override_for(engine_id, "codex")? {
            return Ok(program);
        }
        let instance_program = self
            .instances()?
            .into_iter()
            .find(|instance| instance.id == engine_id)
            .and_then(|instance| instance.program)
            .filter(|program| !program.trim().is_empty());
        Ok(instance_program.unwrap_or_else(|| self.config.codex_program.clone()))
    }
}

pub(in crate::agents::engines) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
