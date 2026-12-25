//! Compiled `DriverFactory` for the native Claude engine family (`orbyn.engine.claude`).

use std::sync::Arc;

use orbyn_contracts::ProviderInstance;

use super::{DriverFactory, DriverFactoryBuilder, DriverFactoryContext, EngineConfig};
use crate::agents::driver::claude::ClaudeDriver;
use crate::agents::driver::{EngineDriver, InstanceEnv};
use crate::error::Result;

pub const CLAUDE_FACTORY_ID: &str = "orbyn.engine.claude";
pub const CLAUDE_FAMILY: &str = "claude";

#[derive(Clone, Copy, Debug, Default)]
pub struct ClaudeDriverFactory;

/// Builds the native Claude CLI driver. Claude never runs through the engine host.
pub(in crate::agents::engines) fn build_claude_driver(
    config: &EngineConfig,
    override_prog: Option<&str>,
) -> Arc<dyn EngineDriver> {
    let prog = override_prog.unwrap_or(&config.claude_program).to_owned();
    Arc::new(
        ClaudeDriver::new(prog, config.approval_timeout).with_task_tools(config.claude_task_tools),
    )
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
        Ok(Some(build_claude_driver(ctx.config, prog)))
    }
    fn build_instance(
        &self,
        ctx: &DriverFactoryContext<'_>,
        inst: &ProviderInstance,
        prog: Option<&str>,
        env: &InstanceEnv,
    ) -> Result<Option<Arc<dyn EngineDriver>>> {
        let base = build_claude_driver(ctx.config, prog);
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
