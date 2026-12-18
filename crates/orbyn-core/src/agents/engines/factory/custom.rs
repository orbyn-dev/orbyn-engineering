//! Compiled `DriverFactory` for custom tiers (ACP, AG-UI, Terminal) and `_local_acp`.

use std::{collections::HashSet, sync::Arc};

use orbyn_contracts::{CustomEngine, EngineTier, ProviderInstance};

use super::known_acp::deepseek_bundled;
use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext};
use crate::agents::agent_access::merge_env;
use crate::agents::antigravity::{self, auth::take_spawn_secret};
use crate::agents::deepseek::runtime::{self as ds, Bundled};
use crate::agents::driver::host::{HostAcpAgent, SecretSource};
use crate::agents::driver::{EngineDriver, InstanceEnv};
use crate::agents::driver::{acp::AcpDriver, agui::AguiDriver, terminal::TerminalDriver};
use crate::agents::engines::instances::LOCAL_ACP_DRIVER;
use crate::agents::engines::known::{KnownEngine, known_engine};
use crate::agents::engines::pi_args;
use crate::error::{CoreError, Result};

pub const CUSTOM_FACTORY_ID: &str = "orbyn.engine.custom";
pub const CUSTOM_FAMILY: &str = "custom";

#[derive(Clone, Copy, Debug, Default)]
pub struct CustomTierFactory;

pub(in crate::agents::engines) fn build_driver(
    ctx: &DriverFactoryContext<'_>,
    mut eng: CustomEngine,
    base: &str,
    prog_ov: Option<&str>,
    env: InstanceEnv,
) -> Result<Arc<dyn EngineDriver>> {
    let known = known_engine(base);
    let kid = known.map(|k| k.id);
    if let Some(p) = prog_ov.filter(|_| kid != Some("deepseek")) {
        eng.target = p.to_owned();
    }
    if kid == Some("pi") {
        pi_args::check(&eng.args)?;
    }
    let dir = ctx.config.cache_dir.as_deref().and_then(|d| d.parent());
    let agy = dir
        .filter(|_| kid == Some("antigravity"))
        .map(|d| antigravity::prepare_engine_launch(d, ctx.store, &mut eng))
        .transpose()?;
    let (mut plain, auth) = agy.map_or((Vec::new(), None), |l| (l.env, l.secret_auth_method));
    merge_env(&mut plain, env.plain);
    let bundled = (kid == Some("deepseek")).then(|| {
        let state = deepseek_bundled(ctx.config);
        if let Bundled::Ready(launch) = &state {
            let mut b = ds::engine(launch);
            (b.id, b.name) = (eng.id.clone(), eng.name.clone());
            (eng, plain) = (b, launch.env.clone());
        }
        state
    });
    let unavailable = matches!(bundled, Some(Bundled::Unavailable { .. }));
    let secret = match auth {
        Some(m) if take_spawn_secret(ctx.store, &ctx.credentials, m)?.is_some() => Some(m),
        _ => None,
    };
    let acp = match eng.tier {
        EngineTier::Acp => {
            let mut a = match known {
                Some(k) => AcpDriver::known(eng.clone(), k),
                None => AcpDriver::new(eng.clone()),
            };
            if let Some(state) = bundled {
                a = a.with_bundled(state);
            }
            a.with_launch_env(plain.clone())
                .with_launch_secrets(env.secrets.clone())
        }
        EngineTier::Agui => return Ok(Arc::new(AguiDriver::new(eng, ctx.http.clone()))),
        EngineTier::Terminal => {
            return Ok(Arc::new(TerminalDriver::new(eng, ctx.terminals.clone())));
        }
        EngineTier::Native => {
            let msg = "Custom engines use the ACP, AG-UI or terminal tier.";
            return Err(CoreError::Invalid(msg.into()));
        }
    };
    if let Some(m) = secret {
        let (s, c) = (ctx.store.clone(), ctx.credentials.clone());
        let src: SecretSource = Arc::new(move || take_spawn_secret(&s, &c, m).ok().flatten());
        return Ok(Arc::new(acp.with_secret_source(src)));
    }
    let rust: Arc<dyn EngineDriver> = Arc::new(acp);
    let Some(hub) = ctx.host.filter(|_| !unavailable) else {
        return Ok(rust);
    };
    let prog = eng.target.clone();
    Ok(match kid {
        Some("cursor") => hub.wrap_cursor(rust, prog, (eng.id != "cursor").then(|| eng.id.clone())),
        Some("muse") => hub.wrap("muse", rust, prog),
        Some("pi") => hub.wrap_args("pi", rust, prog, eng.args.clone()),
        _ => {
            let mut agent = HostAcpAgent::for_engine(&eng, known);
            merge_env(&mut agent.env, plain);
            merge_env(&mut agent.secret_env, env.secrets);
            hub.wrap_acp(rust, agent)
        }
    })
}

impl DriverFactory for CustomTierFactory {
    fn id(&self) -> &'static str {
        CUSTOM_FACTORY_ID
    }
    fn family(&self) -> &'static str {
        CUSTOM_FAMILY
    }
    fn include_in_base_listing(
        &self,
        _: &DriverFactoryContext<'_>,
        _: bool,
        _: &HashSet<String>,
        _: &mut dyn FnMut(&KnownEngine) -> bool,
    ) -> bool {
        false
    }
    fn build_base(
        &self,
        _: &DriverFactoryContext<'_>,
        _: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        Ok(None)
    }
    fn build_instance(
        &self,
        ctx: &DriverFactoryContext<'_>,
        inst: &ProviderInstance,
        prog: Option<&str>,
        env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let (mut eng, ov) = if inst.driver == LOCAL_ACP_DRIVER {
            let ok = |p: &String| !p.trim().is_empty() && !p.contains('\0') && p.len() <= 4096;
            let err = || CoreError::Invalid("A local ACP instance needs a program.".into());
            let target = inst.program.clone().filter(ok).ok_or_else(err)?;
            let name = inst.name.clone().unwrap_or_else(|| inst.id.clone());
            let e = CustomEngine {
                id: inst.id.clone(),
                name,
                tier: EngineTier::Acp,
                target,
                args: Vec::new(),
            };
            (e, None)
        } else {
            let rows = ctx.store.list_custom_engines()?;
            let Some(mut c) = rows.into_iter().find(|e| e.id == inst.driver) else {
                return Ok(None);
            };
            c.id.clone_from(&inst.id);
            c.name = inst.name.clone().unwrap_or(c.name);
            c.target = inst.program.clone().unwrap_or(c.target);
            (c, prog)
        };
        eng.args
            .extend(inst.args.iter().chain(&inst.launch_args).cloned());
        build_driver(ctx, eng, &inst.driver, ov, env.clone()).map(Some)
    }
}

pub(super) fn register(builder: &mut DriverFactoryBuilder) -> Result<()> {
    builder.register(Arc::new(CustomTierFactory)).map(|_| ())
}
