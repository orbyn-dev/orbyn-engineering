//! Compiled `DriverFactory` for the native Claude engine family (`orbyn.engine.claude`).

use std::sync::Arc;

use orbyn_contracts::ProviderInstance;

use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext, EngineConfig};
use crate::agents::driver::claude::ClaudeDriver;
use crate::agents::driver::host::{EnginePath, HostHub, PathSetting};
use crate::agents::driver::{EngineDriver, InstanceEnv};
use crate::error::Result;
use crate::settings::preferences::{CLAUDE_ENGINE_PATH, stored_preference};
use crate::store::Store;

pub const CLAUDE_FACTORY_ID: &str = "orbyn.engine.claude";
pub const CLAUDE_FAMILY: &str = "claude";

#[derive(Clone, Copy, Debug, Default)]
pub struct ClaudeDriverFactory;

/// Builds a native Claude driver, wrapped in `HostHub::wrap_claude` when an engine host is active.
pub(in crate::agents::engines) fn build_claude_driver(
    store: &Arc<Store>,
    host: Option<&HostHub>,
    config: &EngineConfig,
    override_prog: Option<&str>,
) -> Arc<dyn EngineDriver> {
    let prog = override_prog.unwrap_or(&config.claude_program).to_owned();
    let base = ClaudeDriver::new(prog.clone(), config.approval_timeout)
        .with_task_tools(config.claude_task_tools);
    let claude: Arc<dyn EngineDriver> = Arc::new(base);
    let Some(hub) = host else {
        return claude;
    };
    let settings = store.clone();
    let path: PathSetting = Arc::new(move || {
        EnginePath::from_preference(&stored_preference(&settings, CLAUDE_ENGINE_PATH, None)?)
    });
    hub.wrap_claude(claude, prog, path, config.claude_task_tools)
}

impl DriverFactory for ClaudeDriverFactory {
    fn id(&self) -> &'static str {
        CLAUDE_FACTORY_ID
    }
    fn family(&self) -> &'static str {
        CLAUDE_FAMILY
    }
    fn build_base(
        &self,
        ctx: &DriverFactoryContext<'_>,
        prog: Option<&str>,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        Ok(Some(build_claude_driver(
            ctx.store, ctx.host, ctx.config, prog,
        )))
    }
    fn build_instance(
        &self,
        ctx: &DriverFactoryContext<'_>,
        inst: &ProviderInstance,
        prog: Option<&str>,
        env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let base = build_claude_driver(ctx.store, ctx.host, ctx.config, prog);
        let mut target = inst.clone();
        if prog.is_some() {
            target.program = None;
        }
        Ok(base.instance_with_env(&target, env.clone()))
    }
}

pub(super) fn register(builder: &mut DriverFactoryBuilder) -> Result<()> {
    builder.register(Arc::new(ClaudeDriverFactory))?;
    Ok(())
}
