//! Compiled `DriverFactory` instances for the 20 remaining `KNOWN_ENGINES` families.

use std::{collections::HashSet, sync::Arc};

use orbyn_contracts::{CustomEngine, ProviderInstance};

use super::custom::build_driver;
use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext, EngineConfig};
use crate::agents::deepseek::runtime::{self as ds, Bundled};
use crate::agents::driver::{EngineDriver, InstanceEnv, acp::AcpDriver};
use crate::agents::engines::known::{KNOWN_ENGINES, KnownEngine, is_bundled};
use crate::agents::providers::instance_store::declared_endpoint;
use crate::error::{CoreError, Result};

#[rustfmt::skip]
const KNOWN_IDS: [&str; 20] = [
    "orbyn.engine.antigravity", "orbyn.engine.cline", "orbyn.engine.commandcode",
    "orbyn.engine.copilot", "orbyn.engine.deepseek", "orbyn.engine.devin", "orbyn.engine.droid",
    "orbyn.engine.fx", "orbyn.engine.gemini", "orbyn.engine.glm", "orbyn.engine.grok",
    "orbyn.engine.hermes", "orbyn.engine.kilo", "orbyn.engine.kimi", "orbyn.engine.kiro",
    "orbyn.engine.mistral-vibe", "orbyn.engine.muse", "orbyn.engine.omp", "orbyn.engine.opencode",
    "orbyn.engine.pi",
];

#[derive(Clone, Copy)]
pub struct KnownAcpDriverFactory {
    id: &'static str,
    known: &'static KnownEngine,
}

pub(super) fn deepseek_bundled(cfg: &EngineConfig) -> Bundled {
    let data = cfg.cache_dir.as_deref().and_then(std::path::Path::parent);
    let problem = "This Orbyn build does not include the DeepSeek runtime. Install a release build of Orbyn to use DeepSeek.".into();
    ds::resolve(cfg.deepseek_runtime.as_deref(), data).unwrap_or(Bundled::Unavailable { problem })
}

fn is_available(ctx: &DriverFactoryContext<'_>, known: &KnownEngine) -> bool {
    !matches!(known.id, "muse" | "pi") || ctx.host.is_some_and(|h| h.runs_on_host(known.id))
}

fn inst_engine(k: &KnownEngine, inst: &ProviderInstance, prog: Option<&str>) -> CustomEngine {
    let mut e = prog.map_or_else(|| k.as_custom(), |p| k.as_custom_for(p));
    e.id.clone_from(&inst.id);
    e.name = inst.name.clone().unwrap_or(e.name);
    e.args
        .extend(inst.args.iter().chain(&inst.launch_args).cloned());
    e
}

impl DriverFactory for KnownAcpDriverFactory {
    fn id(&self) -> &'static str {
        self.id
    }
    fn family(&self) -> &'static str {
        self.known.id
    }
    fn include_in_base_listing(
        &self,
        ctx: &DriverFactoryContext<'_>,
        overridden: bool,
        custom_ids: &HashSet<String>,
        is_installed: &mut dyn FnMut(&KnownEngine) -> bool,
    ) -> bool {
        let kid = self.known.id;
        let ids = ctx.config.known_engine_ids.as_ref();
        let ok = ids.is_none_or(|l| l.iter().any(|id| id == kid)) && is_available(ctx, self.known);
        let unshadowed = is_bundled(kid) || !custom_ids.contains(kid);
        ok && unshadowed && (is_installed(self.known) || (kid != "deepseek" && overridden))
    }
    fn build_base(
        &self,
        ctx: &DriverFactoryContext<'_>,
        prog: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        if !is_available(ctx, self.known) {
            return Ok(None);
        }
        let p = prog.filter(|_| self.known.id != "deepseek");
        let eng = p.map_or_else(|| self.known.as_custom(), |p| self.known.as_custom_for(p));
        build_driver(ctx, eng, self.known.id, prog, InstanceEnv::default()).map(Some)
    }
    fn build_instance(
        &self,
        ctx: &DriverFactoryContext<'_>,
        inst: &ProviderInstance,
        prog: Option<&str>,
        env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        if !is_available(ctx, self.known) {
            return Ok(None);
        }
        if self.known.id == "deepseek" {
            let mut e = inst_engine(self.known, inst, None);
            e.args.clear();
            e.name = inst.name.clone().unwrap_or_else(|| inst.id.clone());
            return build_driver(ctx, e, "deepseek", None, InstanceEnv::default()).map(Some);
        }
        if self.known.id == "opencode" && declared_endpoint(inst).is_some() {
            let Some(hub) = ctx.host.filter(|h| h.runs_on_host("opencode")) else {
                let msg = "This OpenCode connection uses a server URL, which needs Orbyn's engine host. The engine host is not active here, so Orbyn will not silently use the local OpenCode server. Start the app with the engine host enabled, or clear the server URL on this connection.";
                return Err(CoreError::EngineUnavailable(msg.into()));
            };
            let mut e = inst_engine(self.known, inst, prog.or(inst.program.as_deref()));
            e.name = inst.name.clone().unwrap_or_else(|| inst.id.clone());
            let acp = AcpDriver::known(e.clone(), self.known).with_launch_env(env.plain.clone());
            let wrapped = hub.wrap_opencode(Arc::new(acp), e.target, env.clone());
            return Ok(Some(wrapped));
        }
        let e = inst_engine(self.known, inst, inst.program.as_deref());
        build_driver(ctx, e, self.known.id, prog, env.clone()).map(Some)
    }
}

pub(super) fn register(builder: &mut DriverFactoryBuilder) -> Result<()> {
    let rem = KNOWN_ENGINES.iter().filter(|k| k.id != "cursor");
    for (known, id) in rem.zip(KNOWN_IDS) {
        if id.strip_prefix("orbyn.engine.") != Some(known.id) {
            return Err(CoreError::Internal(format!("Factory id mismatch: {id}")));
        }
        builder.register(Arc::new(KnownAcpDriverFactory { id, known }))?;
    }
    Ok(())
}
