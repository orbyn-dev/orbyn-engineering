use std::collections::HashSet;
use std::sync::Arc;

use orbyn_contracts::{CustomEngine, EngineTier, ProviderInstance};

use super::super::known::{KNOWN_ENGINES, KnownEngine, is_bundled, known_engine};
use super::super::{EngineManager, instances, lock, pi_args};
use crate::agents::driver::EngineDriver;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::agui::AguiDriver;
use crate::agents::driver::terminal::TerminalDriver;
use crate::error::{CoreError, Result};

impl EngineManager {
    fn custom_driver(&self, engine: CustomEngine) -> Result<Arc<dyn EngineDriver>> {
        let id = engine.id.clone();
        self.custom_driver_for_with_env(engine, &id, Vec::new(), Vec::new())
    }

    /// `engine`, launched the way the known engine `base` has to be, if it is one.
    pub(in crate::agents::engines) fn custom_driver_for(
        &self,
        engine: CustomEngine,
        base: &str,
    ) -> Result<Arc<dyn EngineDriver>> {
        self.custom_driver_for_with_env(engine, base, Vec::new(), Vec::new())
    }

    /// As [`EngineManager::custom_driver_for`], with a named connection's non-secret environment
    /// and bound keychain secrets kept apart, so a confined run withholds the secrets on both
    /// the Rust ACP and host ACP launch paths.
    fn custom_driver_for_with_env(
        &self,
        mut engine: CustomEngine,
        base: &str,
        extra_env: Vec<(String, String)>,
        extra_secrets: Vec<(String, String)>,
    ) -> Result<Arc<dyn EngineDriver>> {
        let known = known_engine(base);
        // A saved executable override replaces the program for a known or custom engine,
        // except DeepSeek, which runs Orbyn's bundled runtime.
        if let Some(program) = self.executable_override_for(&engine.id, base)?
            && !known.is_some_and(|known| known.id == "deepseek")
        {
            engine.target = program;
        }
        if known.is_some_and(|known| known.id == "pi") {
            pi_args::check(&engine.args)?;
        }
        let antigravity_launch = if known.is_some_and(|known| known.id == "antigravity")
            && let Some(data_dir) = self.config.cache_dir.as_deref().and_then(|d| d.parent())
        {
            Some(crate::agents::antigravity::prepare_engine_launch(
                data_dir,
                &self.store,
                &mut engine,
            )?)
        } else {
            None
        };
        let (mut launch_env, secret_auth_method) = match antigravity_launch {
            Some(launch) => (launch.env, launch.secret_auth_method),
            None => (Vec::new(), None),
        };
        if !extra_env.is_empty() {
            crate::agents::agent_access::merge_env(&mut launch_env, extra_env);
        }
        // DeepSeek runs only from Orbyn's bundled runtime. Any stored program,
        // argument list or path override is ignored, and PATH is never consulted;
        // a missing or altered runtime becomes the repair message the driver reports.
        let mut bundled: Option<crate::agents::deepseek::runtime::Bundled> = None;
        if known.is_some_and(|known| known.id == "deepseek") {
            let state = self.deepseek_bundled();
            if let crate::agents::deepseek::runtime::Bundled::Ready(launch) = &state {
                // An instance keeps its own id and name; only the launch is the bundled one.
                let mut bundled_engine = crate::agents::deepseek::runtime::engine(launch);
                bundled_engine.id.clone_from(&engine.id);
                bundled_engine.name.clone_from(&engine.name);
                engine = bundled_engine;
                launch_env.clone_from(&launch.env);
            }
            bundled = Some(state);
        }
        let bundled_unavailable = bundled.as_ref().is_some_and(|state| {
            matches!(
                state,
                crate::agents::deepseek::runtime::Bundled::Unavailable { .. }
            )
        });
        let creds = self.credentials();
        let secret_method = match secret_auth_method {
            Some(method)
                if crate::agents::antigravity::auth::take_spawn_secret(
                    &self.store,
                    &creds,
                    method,
                )?
                .is_some() =>
            {
                Some(method)
            }
            _ => None,
        };
        let tier = engine.tier;
        let rust: Arc<dyn EngineDriver> = match tier {
            EngineTier::Acp => {
                let mut acp = match known {
                    Some(known) => AcpDriver::known(engine.clone(), known),
                    None => AcpDriver::new(engine.clone()),
                };
                if let Some(state) = bundled.clone() {
                    acp = acp.with_bundled(state);
                }
                if !launch_env.is_empty() {
                    acp = acp.with_launch_env(launch_env.clone());
                }
                if !extra_secrets.is_empty() {
                    acp = acp.with_launch_secrets(extra_secrets.clone());
                }
                if let Some(method) = secret_method {
                    let store = self.store.clone();
                    let creds = creds.clone();
                    let source: crate::agents::driver::host::SecretSource = Arc::new(move || {
                        crate::agents::antigravity::auth::take_spawn_secret(&store, &creds, method)
                            .ok()
                            .flatten()
                    });
                    acp = acp.with_secret_source(source);
                    return Ok(Arc::new(acp));
                }
                Arc::new(acp)
            }
            EngineTier::Agui => Arc::new(AguiDriver::new(engine.clone(), self.http.clone())),
            EngineTier::Terminal => {
                Arc::new(TerminalDriver::new(engine.clone(), self.terminals.clone()))
            }
            EngineTier::Native => {
                return Err(CoreError::Invalid(
                    "Custom engines use the ACP, AG-UI or terminal tier.".into(),
                ));
            }
        };
        if bundled_unavailable {
            // Never wrap an unavailable bundled runtime in the engine host: the host
            // resolves its program, and could find a dsh on PATH for a missing runtime.
            return Ok(rust);
        }
        Ok(self.hosted_with_env(rust, &engine, known, launch_env, extra_secrets))
    }

    /// The bundled DeepSeek runtime as this manager can launch it. The manager's
    /// cache folder sits inside the data folder, so its parent is Orbyn's data folder.
    fn deepseek_bundled(&self) -> crate::agents::deepseek::runtime::Bundled {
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

    /// Every engine the native ACP driver serves goes through the ACP host when its flag
    /// is on. Cursor keeps its own family flag, and non-ACP tiers are untouched.
    fn hosted_with_env(
        &self,
        inner: Arc<dyn EngineDriver>,
        engine: &CustomEngine,
        known: Option<&'static KnownEngine>,
        extra_env: Vec<(String, String)>,
        extra_secrets: Vec<(String, String)>,
    ) -> Arc<dyn EngineDriver> {
        if engine.tier != EngineTier::Acp {
            return inner;
        }
        let Some(hub) = &self.host else {
            return inner;
        };
        if known.is_some_and(|known| known.id == "cursor") {
            let instance_id = (engine.id != "cursor").then(|| engine.id.clone());
            return hub.wrap_cursor(inner, engine.target.clone(), instance_id);
        }
        if known.is_some_and(|known| known.id == "muse") {
            return hub.wrap("muse", inner, engine.target.clone());
        }
        if known.is_some_and(|known| known.id == "pi") {
            return hub.wrap_args("pi", inner, engine.target.clone(), engine.args.clone());
        }
        let mut agent = crate::agents::driver::host::HostAcpAgent::for_engine(engine, known);
        if !extra_env.is_empty() {
            crate::agents::agent_access::merge_env(&mut agent.env, extra_env);
        }
        if !extra_secrets.is_empty() {
            crate::agents::agent_access::merge_env(&mut agent.secret_env, extra_secrets);
        }
        hub.wrap_acp(inner, agent)
    }

    /// A known engine this manager can launch. Muse Code and Pi have no Rust driver, so each
    /// exists only while the engine host can wrap its family (on by default; `ORBYN_ENGINE_HOST_PI=0`
    /// or `=false` opts out for Pi).
    pub(in crate::agents::engines) fn known_engine_for(
        &self,
        id: &str,
    ) -> Option<&'static KnownEngine> {
        known_engine(id).filter(|known| {
            !matches!(known.id, "muse" | "pi")
                || self
                    .host
                    .as_ref()
                    .is_some_and(|hub| hub.runs_on_host(known.id))
        })
    }

    pub fn driver(&self, id: &str) -> Result<Arc<dyn EngineDriver>> {
        if let Some(driver) = self.base_driver(id)? {
            return Ok(driver);
        }
        let instance = self
            .instances()?
            .into_iter()
            .find(|instance| instance.id == id)
            .ok_or_else(|| CoreError::NotFound(format!("engine {id}")))?;
        self.instance_driver(&instance)
    }

    pub(crate) fn engine_tier_and_family(
        &self,
        id: &str,
    ) -> Option<(orbyn_contracts::EngineTier, String)> {
        let driver = self.driver(id).ok()?;
        let tier = driver.descriptor().tier;
        let family = self
            .instances()
            .ok()
            .and_then(|list| list.into_iter().find(|i| i.id == id).map(|i| i.driver))
            .unwrap_or_else(|| driver.family());
        Some((tier, family))
    }

    /// A built-in, custom or known engine: anything that is not an instance. Custom
    /// comes before known, so a person's own launch of an agent wins.
    fn base_driver(&self, id: &str) -> Result<Option<Arc<dyn EngineDriver>>> {
        // A saved executable override builds the driver with that program, ahead of the
        // cached default driver, so status, probes and runs all see the chosen executable.
        if let Some(program) = self.executable_override_for(id, id)? {
            if let Some(driver) = self.native_driver_with_program(id, &program) {
                return Ok(Some(driver));
            }
            if let Some(known) = self.known_engine_for(id) {
                return self
                    .custom_driver_for(known.as_custom_for(&program), id)
                    .map(Some);
            }
            if let Some(mut own) = self
                .store
                .list_custom_engines()?
                .into_iter()
                .find(|engine| engine.id == id && !is_bundled(&engine.id))
            {
                own.target = program;
                return self.custom_driver(own).map(Some);
            }
        }
        if let Some(driver) = lock(&self.drivers)
            .iter()
            .find(|driver| driver.descriptor().id == id)
        {
            return Ok(Some(driver.clone()));
        }
        let custom = self
            .store
            .list_custom_engines()?
            .into_iter()
            .find(|engine| engine.id == id && !is_bundled(&engine.id));
        match custom.or_else(|| self.known_engine_for(id).map(KnownEngine::as_custom)) {
            Some(engine) => self.custom_driver(engine).map(Some),
            None => Ok(None),
        }
    }

    pub(in crate::agents::engines) fn instance_driver(
        &self,
        instance: &ProviderInstance,
    ) -> Result<Arc<dyn EngineDriver>> {
        // A DeepSeek instance keeps its name and id, but runs Orbyn's bundled
        // runtime: an obsolete program or argument override is ignored.
        if instance.driver == "deepseek" {
            let engine = CustomEngine {
                id: instance.id.clone(),
                name: instance.name.clone().unwrap_or_else(|| instance.id.clone()),
                tier: EngineTier::Acp,
                target: "dsh".to_owned(),
                args: Vec::new(),
            };
            return self.custom_driver_for(engine, "deepseek");
        }
        // The connection's non-secret environment and bound keychain secrets, released only
        // while its endpoint binding matches. Native Claude and Codex attach these to their
        // CLI process; ACP connections get them in their launch environment.
        let launch_env = self.instance_launch_env(instance);
        // An OpenCode connection that declares an external server URL runs through the
        // engine host's native OpenCode family, which attaches to that server. `opencode acp`
        // always starts its own private server and cannot be pointed at another one, so
        // without the host this fails plainly instead of quietly using the local default.
        if instance.driver == "opencode"
            && crate::agents::providers::instance_store::declared_endpoint(instance).is_some()
        {
            let Some(hub) = self
                .host
                .as_ref()
                .filter(|hub| hub.runs_on_host("opencode"))
            else {
                return Err(CoreError::EngineUnavailable(
                    "This OpenCode connection uses a server URL, which needs Orbyn's engine host. The engine host is not active here, so Orbyn will not silently use the local OpenCode server. Start the app with the engine host enabled, or clear the server URL on this connection."
                        .into(),
                ));
            };
            let known = known_engine("opencode")
                .ok_or_else(|| CoreError::Internal("OpenCode is not a known engine.".into()))?;
            let program = self
                .executable_override_for(&instance.id, &instance.driver)?
                .or_else(|| instance.program.clone());
            let mut engine = program
                .as_deref()
                .map_or_else(|| known.as_custom(), |program| known.as_custom_for(program));
            engine.id.clone_from(&instance.id);
            engine.name = instance.name.clone().unwrap_or_else(|| instance.id.clone());
            engine.args.extend(instance.args.iter().cloned());
            engine.args.extend(instance.launch_args.iter().cloned());
            let inner: Arc<dyn EngineDriver> = Arc::new(
                AcpDriver::known(engine.clone(), known).with_launch_env(launch_env.plain.clone()),
            );
            return Ok(hub.wrap_opencode(inner, engine.target.clone(), launch_env));
        }
        // An executable override for this connection (or its family) wins over the
        // instance's own program field and the engine default.
        if let Some(program) = self.executable_override_for(&instance.id, &instance.driver)?
            && let Some(native) = self.native_driver_with_program(&instance.driver, &program)
        {
            let mut plain = instance.clone();
            plain.program = None;
            if let Some(driver) = native.instance_with_env(&plain, launch_env.clone()) {
                return Ok(driver);
            }
        }
        let base = self.base_driver(&instance.driver)?;
        if instance.driver == instances::LOCAL_ACP_DRIVER && base.is_none() {
            let target = instance
                .program
                .clone()
                .filter(|program| {
                    !program.trim().is_empty() && !program.contains('\0') && program.len() <= 4096
                })
                .ok_or_else(|| {
                    CoreError::Invalid("A local ACP instance needs a program.".into())
                })?;
            let mut args = instance.args.clone();
            args.extend(instance.launch_args.iter().cloned());
            let engine = CustomEngine {
                id: instance.id.clone(),
                name: instance.name.clone().unwrap_or_else(|| instance.id.clone()),
                tier: EngineTier::Acp,
                target,
                args,
            };
            let rust: Arc<dyn EngineDriver> =
                Arc::new(
                    AcpDriver::new(engine.clone())
                        .with_launch_env(launch_env.plain.clone())
                        .with_launch_secrets(launch_env.secrets.clone()),
                );
            return Ok(self.hosted_with_env(
                rust,
                &engine,
                None,
                launch_env.plain.clone(),
                launch_env.secrets.clone(),
            ));
        }
        let base =
            base.ok_or_else(|| CoreError::NotFound(format!("engine {}", instance.driver)))?;
        if let Some(driver) = base.instance_with_env(instance, launch_env.clone()) {
            return Ok(driver);
        }
        let custom = self
            .store
            .list_custom_engines()?
            .into_iter()
            .find(|engine| engine.id == instance.driver)
            .or_else(|| {
                known_engine(&instance.driver).map(|known| {
                    instance
                        .program
                        .as_deref()
                        .map_or_else(|| known.as_custom(), |program| known.as_custom_for(program))
                })
            })
            .ok_or_else(|| {
                CoreError::Invalid(format!("{} cannot have instances.", instance.driver))
            })?;
        let mut args = custom.args;
        args.extend(instance.args.iter().cloned());
        args.extend(instance.launch_args.iter().cloned());
        let target = instance.program.clone().unwrap_or(custom.target);
        let name = instance.name.clone().unwrap_or(custom.name);
        self.custom_driver_for_with_env(
            CustomEngine {
                id: instance.id.clone(),
                name,
                tier: custom.tier,
                target,
                args,
            },
            &instance.driver,
            launch_env.plain,
            launch_env.secrets,
        )
    }

    pub(in crate::agents::engines) fn instances(&self) -> Result<Vec<ProviderInstance>> {
        let value = crate::settings::preferences::stored_preference(
            &self.store,
            instances::PREFERENCE,
            None,
        )?;
        instances::parse(&value)
    }

    /// Refuses a list of instances that could not launch as written.
    pub fn check_instances(&self, list: &[ProviderInstance]) -> Result<()> {
        instances::check(list, |id| {
            self.base_driver(id)
                .ok()
                .flatten()
                .map(|driver| driver.descriptor().tier)
        })
    }

    /// Resolves `"claude"` or a Claude `ProviderInstance` to `(binary, config_dir, base_url)`.
    pub fn claude_instance_config(
        &self,
        engine_id: &str,
    ) -> Result<(String, Option<String>, Option<String>)> {
        if engine_id == "claude" {
            let program = self
                .executable_override_for("claude", "claude")?
                .unwrap_or_else(|| self.config.claude_program.clone());
            return Ok((program, None, None));
        }
        if let Some(instance) = self
            .instances()?
            .into_iter()
            .find(|instance| instance.id == engine_id)
        {
            if instance.driver != "claude" {
                return Err(CoreError::Invalid(format!(
                    "{engine_id} is not a Claude engine."
                )));
            }
            return Ok((
                self.executable_override_for(&instance.id, &instance.driver)?
                    .or_else(|| {
                        instance
                            .program
                            .clone()
                            .filter(|program| !program.trim().is_empty())
                    })
                    .unwrap_or_else(|| self.config.claude_program.clone()),
                instance.config_dir,
                instance.base_url,
            ));
        }
        if self.base_driver(engine_id)?.is_some() {
            return Err(CoreError::Invalid(format!(
                "{engine_id} is not a Claude engine."
            )));
        }
        Err(CoreError::NotFound(format!("engine {engine_id}")))
    }

    /// The name the status list shows for an engine, or its id when none is known.
    pub(crate) fn display_name(&self, id: &str) -> String {
        self.driver(id)
            .ok()
            .map(|driver| driver.descriptor().name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| id.to_owned())
    }

    /// Refuses a new run on an instance that was turned off.
    pub fn check_enabled(&self, id: &str) -> Result<()> {
        let off = self
            .instances()?
            .iter()
            .any(|instance| instance.id == id && !instance.enabled);
        if off {
            return Err(CoreError::Invalid(format!(
                "{} is turned off.",
                self.display_name(id)
            )));
        }
        Ok(())
    }

    pub(in crate::agents::engines) fn all_drivers(&self) -> Result<Vec<Arc<dyn EngineDriver>>> {
        let has_managed_agy = self
            .config
            .cache_dir
            .as_deref()
            .and_then(|d| d.parent())
            .is_some_and(|data_dir| {
                crate::agents::antigravity::runtime::resolve_managed(data_dir)
                    .ok()
                    .flatten()
                    .is_some()
            });
        self.all_drivers_with(|engine| {
            engine.is_installed()
                || (engine.id == "deepseek" && self.config.deepseek_runtime.is_some())
                || (engine.id == "antigravity" && has_managed_agy)
        })
    }

    pub(in crate::agents::engines) fn all_drivers_with(
        &self,
        mut is_installed: impl FnMut(&KnownEngine) -> bool,
    ) -> Result<Vec<Arc<dyn EngineDriver>>> {
        let mut drivers: Vec<Arc<dyn EngineDriver>> = Vec::new();
        for driver in lock(&self.drivers).clone() {
            let id = driver.descriptor().id;
            // Rebuild a cached driver whose connection has a saved executable override so
            // status, probes and model lists follow the chosen program.
            if let Some(program) = self.executable_override_for(&id, &id)? {
                if let Some(fresh) = self.native_driver_with_program(&id, &program) {
                    drivers.push(fresh);
                    continue;
                }
                if let Some(known) = self.known_engine_for(&id)
                    && let Ok(fresh) = self.custom_driver_for(known.as_custom_for(&program), &id)
                {
                    drivers.push(fresh);
                    continue;
                }
            }
            drivers.push(driver);
        }
        let custom = self.store.list_custom_engines()?;
        for engine in KNOWN_ENGINES {
            let overridden = self
                .executable_override_for(engine.id, engine.id)
                .ok()
                .flatten();
            if self
                .config
                .known_engine_ids
                .as_ref()
                .is_none_or(|ids| ids.iter().any(|id| id == engine.id))
                && self.known_engine_for(engine.id).is_some()
                && (is_installed(engine) || overridden.is_some())
                && !drivers
                    .iter()
                    .any(|existing| existing.descriptor().id == engine.id)
                && !custom.iter().any(|own| own.id == engine.id)
            {
                drivers.push(self.custom_driver(engine.as_custom())?);
            }
        }
        let custom_ids: HashSet<String> = custom.iter().map(|own| own.id.clone()).collect();
        for engine in custom {
            // A bundled engine is never overridden by a stored custom engine row.
            if is_bundled(&engine.id) {
                continue;
            }
            if let Some(registry_id) = engine.id.strip_prefix("acp-")
                && let Some(known_id) =
                    crate::agents::acp_registry::built_in_engine_for_registry_agent(registry_id)
                && (drivers
                    .iter()
                    .any(|existing| existing.descriptor().id == known_id)
                    || custom_ids.contains(known_id))
            {
                continue;
            }
            drivers.push(self.custom_driver(engine)?);
        }
        for instance in self.instances()? {
            if !instance.enabled {
                continue;
            }
            // A driver since removed leaves the instance listed nowhere, not the
            // whole engine list failed.
            if let Ok(driver) = self.instance_driver(&instance) {
                drivers.push(driver);
            }
        }
        Ok(drivers)
    }
}
